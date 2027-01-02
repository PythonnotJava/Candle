fn scheduler() -> &'static Mutex<Scheduler> {
    static SCHEDULER: OnceLock<Mutex<Scheduler>> = OnceLock::new();
    SCHEDULER.get_or_init(|| {
        Mutex::new(Scheduler {
            ready: VecDeque::new(),
            timers: Vec::new(),
            next_timer_sequence: 0,
        })
    })
}

// The heap allocates one CandleObject per value. Large suspension frames
// and array descriptors are cold, so keep them out of every string, list
// and ordinary instance. These boxes belong to the object, not to the GC.
struct GeneratorData {
    resume: unsafe extern "C" fn(*mut CandleObject) -> bool,
    close: unsafe extern "C" fn(*mut CandleObject) -> bool,
    state: i64,
    current: u64,
    current_is_reference: bool,
    slots: Vec<u64>,
    reference_mask: u64,
}

struct StreamData {
    state: StreamState,
    resume: unsafe extern "C" fn(*mut CandleObject),
    close: unsafe extern "C" fn(*mut CandleObject),
    suspend_state: i64,
    current: u64,
    current_is_reference: bool,
    error: *mut CandleObject,
    next_request: *mut CandleObject,
    awaiting: *mut CandleObject,
    slots: Vec<u64>,
    reference_mask: u64,
}

struct FutureData {
    state: FutureState,
    value: u64,
    value_is_reference: bool,
    error: *mut CandleObject,
    continuations: Vec<Continuation>,
    resume: Option<unsafe extern "C" fn(*mut CandleObject)>,
    suspend_state: i64,
    slots: Vec<u64>,
    reference_mask: u64,
    awaiting: *mut CandleObject,
}

struct ArrayData {
    read_tag: std::sync::atomic::AtomicU64,
    // Each independently writable view owns a handle. A reader keeps an
    // immutable snapshot, without holding a lock across Candle callbacks.
    data: std::sync::RwLock<std::sync::Arc<Vec<f64>>>,
    shape: Vec<i64>,
    size: usize,
}
// Fixed-size instance fields and closure captures need no growable Vec.
// The limits are chosen to fit the same payload as a file or HTTP response.
enum Slots<const N: usize> {
    Inline { len: u8, values: [u64; N] },
    Heap(Box<[u64]>),
}

impl<const N: usize> Slots<N> {
    fn zeroed(len: usize) -> Self {
        if len <= N {
            Self::Inline { len: len as u8, values: [0; N] }
        } else {
            Self::Heap(vec![0; len].into_boxed_slice())
        }
    }
}

impl<const N: usize> std::ops::Deref for Slots<N> {
    type Target = [u64];

    fn deref(&self) -> &[u64] {
        match self {
            Self::Inline { len, values } => &values[..*len as usize],
            Self::Heap(values) => values,
        }
    }
}

impl<const N: usize> std::ops::DerefMut for Slots<N> {
    fn deref_mut(&mut self) -> &mut [u64] {
        match self {
            Self::Inline { len, values } => &mut values[..*len as usize],
            Self::Heap(values) => values,
        }
    }
}

// Instance slots never resize. Atomic words allow independent workers to
// use the same instance without serializing all instances on the heap lock.
type FieldWord = std::sync::atomic::AtomicU64;
type InstanceFields = std::sync::Arc<[FieldWord]>;

// Disjoint-index writes must not borrow the entire Vec header mutably.
// Capture its writable allocation pointer under exclusive access at each
// structural change. The LLVM fast path then only reads the header. Resizing
// still requires exclusive access, as does writing any individual element.
// The native release backend reads only this explicitly laid out prefix,
// never Vec's unspecified representation. Keep mutations behind these methods.
#[repr(C)]
struct ListWords {
    len: usize,
    base: *mut u64,
    items: Vec<u64>,
}
impl From<Vec<u64>> for ListWords {
    fn from(mut items: Vec<u64>) -> Self {
        let base = items.as_mut_ptr();
        Self { len: items.len(), base, items }
    }
}
impl FromIterator<u64> for ListWords {
    fn from_iter<T: IntoIterator<Item = u64>>(it: T) -> Self {
        Self::from(Vec::from_iter(it))
    }
}
impl std::ops::Deref for ListWords {
    type Target = Vec<u64>;
    fn deref(&self) -> &Self::Target { &self.items }
}
impl ListWords {
    fn refresh(&mut self) {
        self.len = self.items.len();
        self.base = self.items.as_mut_ptr();
    }
    fn push(&mut self, word: u64) {
        // Keep amortized O(1) growth, but cap unused space for large buffers.
        // Do not penalize small lists with extra allocation requests.
        let len = self.items.len();
        if len == self.items.capacity() && len >= 4096 {
            // Insert one intermediate step between powers of two. A buffer
            // grown from empty never reserves more than ordinary doubling.
            let step = if len.is_power_of_two() {
                len / 2
            } else {
                (len / 2).min(len.next_power_of_two() - len)
            };
            self.items.reserve_exact(step);
        }
        self.items.push(word);
        self.refresh();
    }
    fn extend_from_slice(&mut self, words: &[u64]) {
        self.items.extend_from_slice(words);
        self.refresh();
    }
    fn remove(&mut self, index: usize) {
        self.items.remove(index);
        self.refresh();
    }
}

// Primitive repr makes the List variant a C-layout struct prefixed by its
// u8 discriminant. See native_list_header.ll.in for the native x64 reader.
#[repr(u8)]
enum ObjectPayload {
    /// Packed package storage contains no references into the managed heap.
    NativeBytes(Box<candle_typed_data::Buffer>),
    /// Engine handles have no GC children. Type erasure keeps optional code out of heap drop glue.
    NativeResource(Box<dyn std::any::Any + Send + Sync>),
    String(ManagedString),
    Type {
        represented_id: u32,
        name: Vec<u8>,
        parent_id: u32,
    },
    Boxed {
        bits: u64,
    },
    Instance {
        fields: InstanceFields,
        reference_mask: u64,
    },
    List {
        elements: ListWords,
        elements_are_references: bool,
    } = 6,
    ListIterator {
        list: *mut CandleObject,
        index: i64,
    },
    StringIterator {
        string: *mut CandleObject,
        /// Byte offset of the scalar returned by `current`, or -1 before the
        /// first `moveNext`. Kept in bytes so iteration stays O(1) per step.
        current_offset: i64,
        /// Byte offset of the next scalar to visit.
        next_offset: i64,
    },
    Generator(Box<GeneratorData>),
    Stream(Box<StreamData>),
    Future(Box<FutureData>),
    Set {
        elements: Vec<u64>,
        elements_are_references: bool,
    },
    Map {
        entries: Vec<(u64, u64)>,
        keys_are_references: bool,
        values_are_references: bool,
    },
    Closure {
        function: *const c_void,
        captures: Slots<3>,
        reference_mask: u64,
    },
    Cell {
        value: u64,
        value_is_reference: bool,
    },
    HttpResponse {
        status_code: i64,
        headers: Box<[(Vec<u8>, Vec<u8>)]>,
        body: Vec<u8>,
    },
    FileHandle {
        // Validated FileMode values 1..=7 fit beside the discriminant,
        // keeping the entire managed object within 64 bytes on Windows.
        mode: u8,
        file: Option<std::fs::File>,
        path: Box<str>,
        content_type: i64,
        encoding: i64,
    },
    AtomicInt {
        value: std::sync::atomic::AtomicI64,
    },
    // Panum Array 支持
    Array(Box<ArrayData>),
}

#[cfg(target_pointer_width = "64")]
const _: () = {
    assert!(std::mem::offset_of!(CandleObject, payload) == 8);
    assert!(std::mem::align_of::<ListWords>() == 8);
    assert!(std::mem::offset_of!(ListWords, len) == 0);
    assert!(std::mem::offset_of!(ListWords, base) == 8);
};

// New object files must fail to link, rather than read an incompatible layout,
// with an older runtime. Existing callers still use the unchanged C functions.
#[cfg(target_pointer_width = "64")]
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_list_header_v1() {}

impl ObjectPayload {
    fn as_generator(&self) -> Option<&GeneratorData> {
        match self {
            Self::Generator(value) => Some(value),
            _ => None,
        }
    }

    fn as_generator_mut(&mut self) -> Option<&mut GeneratorData> {
        match self {
            Self::Generator(value) => Some(value),
            _ => None,
        }
    }

    fn as_stream(&self) -> Option<&StreamData> {
        match self {
            Self::Stream(value) => Some(value),
            _ => None,
        }
    }

    fn as_stream_mut(&mut self) -> Option<&mut StreamData> {
        match self {
            Self::Stream(value) => Some(value),
            _ => None,
        }
    }

    fn as_future(&self) -> Option<&FutureData> {
        match self {
            Self::Future(value) => Some(value),
            _ => None,
        }
    }

    fn as_future_mut(&mut self) -> Option<&mut FutureData> {
        match self {
            Self::Future(value) => Some(value),
            _ => None,
        }
    }

    fn as_array(&self) -> Option<&ArrayData> {
        match self {
            Self::Array(value) => Some(value),
            _ => None,
        }
    }
}

static ACTIVE_PARALLEL_REGIONS: AtomicUsize = AtomicUsize::new(0);

struct ParallelRegionGuard {
    nested: bool,
    initial_allocations: u64,
}
