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
        fields: Slots<4>,
        reference_mask: u64,
    },
    List {
        elements: Vec<u64>,
        elements_are_references: bool,
    },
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
        file: Option<std::fs::File>,
        path: Box<str>,
        mode: i64,
        content_type: i64,
        encoding: i64,
    },
    AtomicInt {
        value: std::sync::atomic::AtomicI64,
    },
    // Panum Array 支持
    Array(Box<ArrayData>),
}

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
