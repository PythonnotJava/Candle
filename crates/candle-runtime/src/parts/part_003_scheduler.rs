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

enum ObjectPayload {
    String(Vec<u8>),
    Type {
        represented_id: u32,
        name: Vec<u8>,
        parent_id: u32,
    },
    Boxed {
        bits: u64,
    },
    Instance {
        fields: Vec<u64>,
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
    Generator {
        resume: unsafe extern "C" fn(*mut CandleObject) -> bool,
        close: unsafe extern "C" fn(*mut CandleObject) -> bool,
        state: i64,
        current: u64,
        current_is_reference: bool,
        slots: Vec<u64>,
        reference_mask: u64,
    },
    Stream {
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
    },
    Future {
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
    },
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
        captures: Vec<u64>,
        reference_mask: u64,
    },
    Cell {
        value: u64,
        value_is_reference: bool,
    },
    HttpResponse {
        status_code: i64,
        headers: Vec<(Vec<u8>, Vec<u8>)>,
        body: Vec<u8>,
    },
    FileHandle {
        file: Option<std::fs::File>,
        path: String,
        mode: i64,
        content_type: i64,
        encoding: i64,
    },
    AtomicInt {
        value: std::sync::atomic::AtomicI64,
    },
    // Panum Array 支持
    Array {
        data: Vec<f64>,          // 数据缓冲区（简化版，只支持 f64）
        shape: Vec<i64>,         // 形状
        strides: Vec<i64>,       // 步长
        offset: usize,           // 偏移量（用于视图）
        dtype: u8,               // 数据类型 (0=int, 1=float, 2=double, ...)
    },
}

static ACTIVE_PARALLEL_REGIONS: AtomicUsize = AtomicUsize::new(0);

struct ParallelRegionGuard;