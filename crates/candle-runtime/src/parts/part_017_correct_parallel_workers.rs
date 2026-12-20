fn correct_parallel_workers(configured: Option<i64>, available: usize) -> Result<usize, String> {
    let available = available.max(1);
    match configured {
        None | Some(0) => Ok(available),
        Some(value) if value < 0 => Err("`parallel.max_workers` cannot be negative".into()),
        Some(value) => Ok(usize::try_from(value)
            .unwrap_or(usize::MAX)
            .min(available)
            .max(1)),
    }
}

fn parallel_worker_limit() -> usize {
    let available = std::thread::available_parallelism()
        .map(usize::from)
        .unwrap_or(1)
        .max(1);
    let path = std::env::var_os("CANDLE_CONFIG")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from(DEFAULT_CANDLE_CONFIG));
    let configured = match std::fs::read_to_string(&path) {
        Ok(config) => match parse_parallel_max_workers(&config) {
            Ok(value) => value,
            Err(error) => {
                eprintln!(
                    "warning: cannot use parallel configuration `{}`: {}; using all {} available CPU workers",
                    path.display(),
                    error,
                    available
                );
                return available;
            }
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => {
            eprintln!(
                "warning: cannot read parallel configuration `{}`: {}; using all {} available CPU workers",
                path.display(),
                error,
                available
            );
            return available;
        }
    };
    match correct_parallel_workers(configured, available) {
        Ok(workers) => workers,
        Err(error) => {
            eprintln!(
                "warning: invalid parallel configuration `{}`: {}; using all {} available CPU workers",
                path.display(),
                error,
                available
            );
            available
        }
    }
}

/// Shared abort state for one parallel region.
///
/// A worker that hits a Candle `throw` records the exception object here
/// (first writer wins) and flips `cancelled`, so the remaining workers stop
/// pulling new iterations. After `join` the starter thread re-raises it as its
/// own pending exception, which lets `try { parallel for ... } catch` work
/// instead of aborting the process.
struct ParallelFailure {
    error: AtomicUsize,
    cancelled: std::sync::atomic::AtomicBool,
}

impl ParallelFailure {
    fn new() -> Self {
        Self {
            error: AtomicUsize::new(0),
            cancelled: std::sync::atomic::AtomicBool::new(false),
        }
    }

    /// Take the calling worker's pending exception (if any) into `self`.
    fn record(&self) {
        // SAFETY: `candle_rt_exception_take` returns this thread's exception slot.
        let taken = unsafe { candle_rt_exception_take() };
        if taken.is_null() {
            return;
        }
        let _ = self.error.compare_exchange(
            0,
            taken as usize,
            Ordering::AcqRel,
            Ordering::Relaxed,
        );
        self.cancelled
            .store(true, std::sync::atomic::Ordering::Release);
    }

    fn is_cancelled(&self) -> bool {
        self.cancelled.load(std::sync::atomic::Ordering::Acquire)
    }

    /// Re-raise the recorded exception on the calling (starter) thread.
    fn propagate(&self) {
        let value = self.error.load(Ordering::Acquire);
        if value != 0 {
            candle_rt_exception_set(value as *mut CandleObject);
        }
    }
}

fn parallel_workers_for(work_items: usize) -> usize {
    parallel_worker_limit().min(work_items.max(1)).max(1)
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_parallel_abort() -> ! {
    eprintln!("Candle parallel worker failed");
    std::process::abort();
}

fn parallel_run_with_workers(tasks: &[usize], workers: usize) -> bool {
    let _region = ParallelRegionGuard::enter();
    if tasks.is_empty() {
        return true;
    }
    let workers = workers.min(tasks.len()).max(1);
    let barrier = SafepointBarrier::new();
    let failure = ParallelFailure::new();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let done = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(workers);
        for _ in 0..workers {
            let next = &next;
            let barrier = &barrier;
            let done = &done;
            let failure = &failure;
            handles.push(scope.spawn(move || {
                loop {
                    safepoint_barrier_poll(barrier, workers);
                    if failure.is_cancelled() {
                        break;
                    }
                    let index = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(address) = tasks.get(index).copied() else {
                        break;
                    };
                    let function: unsafe extern "C" fn() = unsafe { std::mem::transmute(address) };
                    unsafe { function() };
                    // A task may `throw`; take its exception into the shared slot
                    // and cancel the rest of this region.
                    if unsafe { candle_rt_exception_has() } {
                        failure.record();
                        break;
                    }
                }
                // Mark self as done. Then spin-poll until all workers are done
                // so that any late safepoint requests can still reach consensus.
                done.fetch_add(1, Ordering::Release);
                while done.load(Ordering::Acquire) < workers {
                    safepoint_barrier_poll(barrier, workers);
                    std::hint::spin_loop();
                }
                // All workers are done; no more allocations can happen.
                // Handle any final pending safepoint.
                safepoint_barrier_poll(barrier, workers);
            }));
        }
        let ok = handles.into_iter().all(|handle| handle.join().is_ok());
        failure.propagate();
        ok
    })
}

/// Executes capture-free Candle task functions concurrently and joins them.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_rt_parallel_run(tasks: *const *const c_void, count: i64) -> bool {
    if tasks.is_null() || count < 0 {
        return false;
    }
    let Ok(count) = usize::try_from(count) else {
        return false;
    };
    // SAFETY: generated code passes an array containing exactly `count` entries.
    let tasks: Vec<usize> = unsafe { slice::from_raw_parts(tasks, count) }
        .iter()
        .map(|task| *task as usize)
        .collect();
    parallel_run_with_workers(&tasks, parallel_workers_for(tasks.len()))
}

fn parallel_for_with_workers(task: usize, start: i64, end: i64, workers: usize) -> bool {
    let _region = ParallelRegionGuard::enter();
    if task == 0 || start >= end {
        return task != 0;
    }
    let workers = workers.min((end - start) as usize).max(1);
    let barrier = SafepointBarrier::new();
    let failure = ParallelFailure::new();
    let done = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(workers);
        for worker in 0..workers {
            let barrier = &barrier;
            let done = &done;
            let failure = &failure;
            handles.push(scope.spawn(move || {
                let function: unsafe extern "C" fn(i64) = unsafe { std::mem::transmute(task) };
                let mut index = start + worker as i64;
                while index < end && !failure.is_cancelled() {
                    unsafe { function(index) };
                    if unsafe { candle_rt_exception_has() } {
                        failure.record();
                        break;
                    }
                    index += workers as i64;
                    safepoint_barrier_poll(barrier, workers);
                }
                done.fetch_add(1, Ordering::Release);
                while done.load(Ordering::Acquire) < workers {
                    safepoint_barrier_poll(barrier, workers);
                    std::hint::spin_loop();
                }
                safepoint_barrier_poll(barrier, workers);
            }));
        }
        let ok = handles.into_iter().all(|handle| handle.join().is_ok());
        failure.propagate();
        ok
    })
}

fn parallel_for_reduce_add_with_workers(
    task: usize,
    start: i64,
    end: i64,
    workers: usize,
) -> Option<i64> {
    let _region = ParallelRegionGuard::enter();
    if task == 0 {
        return None;
    }
    if start >= end {
        return Some(0);
    }
    let workers = workers.min((end - start) as usize).max(1);
    let barrier = SafepointBarrier::new();
    let failure = ParallelFailure::new();
    let done = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(workers);
        for worker in 0..workers {
            let barrier = &barrier;
            let done = &done;
            let failure = &failure;
            handles.push(scope.spawn(move || {
                let function: unsafe extern "C" fn(i64) -> i64 =
                    unsafe { std::mem::transmute(task) };
                let mut subtotal = 0i64;
                let mut index = start + worker as i64;
                while index < end && !failure.is_cancelled() {
                    subtotal = subtotal.wrapping_add(unsafe { function(index) });
                    if unsafe { candle_rt_exception_has() } {
                        failure.record();
                        break;
                    }
                    index += workers as i64;
                    safepoint_barrier_poll(barrier, workers);
                }
                done.fetch_add(1, Ordering::Release);
                while done.load(Ordering::Acquire) < workers {
                    safepoint_barrier_poll(barrier, workers);
                    std::hint::spin_loop();
                }
                safepoint_barrier_poll(barrier, workers);
                subtotal
            }));
        }
        let mut total = 0i64;
        for handle in handles {
            total = total.wrapping_add(handle.join().ok()?);
        }
        failure.propagate();
        Some(total)
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_rt_parallel_for_reduce_add(
    task: *const c_void,
    start: i64,
    end: i64,
    output: *mut i64,
) -> bool {
    if task.is_null() || output.is_null() {
        return false;
    }
    let Some(total) = parallel_for_reduce_add_with_workers(
        task as usize,
        start,
        end,
        parallel_workers_for((end - start).max(0) as usize),
    ) else {
        return false;
    };
    // SAFETY: generated code passes a valid stack slot that remains live until join completes.
    unsafe { output.write(total) };
    true
}

/// Worker-local reduction with an explicit combine op.
///
/// `op`: 0 = add (also used for `-=`), 1 = multiply, 2 = min, 3 = max.
/// All four are associative, so each worker folds its own stride subset with
/// the loop variable's neutral element and the main thread folds the subtotals
/// (for `-=` the caller subtracts; see codegen).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_rt_parallel_for_reduce(
    task: *const c_void,
    start: i64,
    end: i64,
    output: *mut i64,
    op: i64,
) -> bool {
    if task.is_null() || output.is_null() {
        return false;
    }
    let Some(total) = parallel_for_reduce_with_workers(
        task as usize,
        start,
        end,
        parallel_workers_for((end - start).max(0) as usize),
        op,
    ) else {
        return false;
    };
    // SAFETY: generated code passes a valid stack slot that remains live until join completes.
    unsafe { output.write(total) };
    true
}

fn parallel_for_reduce_identity(op: i64) -> i64 {
    match op {
        1 => 1,
        2 => i64::MAX,
        3 => i64::MIN,
        _ => 0,
    }
}

fn parallel_for_reduce_combine(op: i64, left: i64, right: i64) -> i64 {
    match op {
        1 => left.wrapping_mul(right),
        2 => left.min(right),
        3 => left.max(right),
        _ => left.wrapping_add(right),
    }
}

fn parallel_for_reduce_with_workers(
    task: usize,
    start: i64,
    end: i64,
    workers: usize,
    op: i64,
) -> Option<i64> {
    let _region = ParallelRegionGuard::enter();
    if task == 0 {
        return None;
    }
    if start >= end {
        return Some(parallel_for_reduce_identity(op));
    }
    let workers = workers.min((end - start) as usize).max(1);
    let barrier = SafepointBarrier::new();
    let failure = ParallelFailure::new();
    let done = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(workers);
        for worker in 0..workers {
            let barrier = &barrier;
            let done = &done;
            let failure = &failure;
            handles.push(scope.spawn(move || {
                let function: unsafe extern "C" fn(i64) -> i64 =
                    unsafe { std::mem::transmute(task) };
                let mut subtotal = parallel_for_reduce_identity(op);
                let mut index = start + worker as i64;
                while index < end && !failure.is_cancelled() {
                    let contribution = unsafe { function(index) };
                    if unsafe { candle_rt_exception_has() } {
                        failure.record();
                        break;
                    }
                    subtotal = parallel_for_reduce_combine(op, subtotal, contribution);
                    index += workers as i64;
                    safepoint_barrier_poll(barrier, workers);
                }
                done.fetch_add(1, Ordering::Release);
                while done.load(Ordering::Acquire) < workers {
                    safepoint_barrier_poll(barrier, workers);
                    std::hint::spin_loop();
                }
                safepoint_barrier_poll(barrier, workers);
                subtotal
            }));
        }
        let mut total = parallel_for_reduce_identity(op);
        for handle in handles {
            total = parallel_for_reduce_combine(op, total, handle.join().ok()?);
        }
        failure.propagate();
        Some(total)
    })
}

/// Executes a canonical integer range loop across the configured CPU workers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_rt_parallel_for(task: *const c_void, start: i64, end: i64) -> bool {
    if task.is_null() || start >= end {
        return !task.is_null();
    }
    parallel_for_with_workers(
        task as usize,
        start,
        end,
        parallel_workers_for((end - start) as usize),
    )
}

// --- AtomicInt ABI ---

/// Creates a new AtomicInt initialized to `initial`.
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_atomic_int_new(initial: i64) -> *mut CandleObject {
    heap()
        .lock()
        .expect("Candle heap lock poisoned")
        .allocate(
            ObjectPayload::AtomicInt {
                value: std::sync::atomic::AtomicI64::new(initial),
            },
            TYPE_ATOMIC_INT,
        )
}

/// Atomically loads the current value.
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_atomic_int_load(object: *mut CandleObject) -> i64 {
    if object.is_null() {
        return 0;
    }
    match &unsafe { &*object }.payload {
        ObjectPayload::AtomicInt { value } => value.load(Ordering::SeqCst),
        _ => 0,
    }
}

/// Atomically stores a new value.
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_atomic_int_store(object: *mut CandleObject, new_value: i64) {
    if object.is_null() {
        return;
    }
    if let ObjectPayload::AtomicInt { value } = &unsafe { &*object }.payload {
        value.store(new_value, Ordering::SeqCst);
    }
}

/// Atomically adds `delta` and returns the previous value.
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_atomic_int_add(object: *mut CandleObject, delta: i64) -> i64 {
    if object.is_null() {
        return 0;
    }
    match &unsafe { &*object }.payload {
        ObjectPayload::AtomicInt { value } => value.fetch_add(delta, Ordering::SeqCst),
        _ => 0,
    }
}

/// Atomically compares current value with `expected`; if equal, stores `desired`
/// and returns true; otherwise returns false.
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_atomic_int_compare_and_swap(
    object: *mut CandleObject,
    expected: i64,
    desired: i64,
) -> bool {
    if object.is_null() {
        return false;
    }
    match &unsafe { &*object }.payload {
        ObjectPayload::AtomicInt { value } => value
            .compare_exchange(expected, desired, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok(),
        _ => false,
    }
}

// === Rust FFI Extension: serde_json example ===
// Demonstrates calling a Rust third-party library from Candle via ellipsis


/// Parse a JSON string and extract an integer value by key.
/// Called from Candle via: ellipsis int jsonGetInt(String json, String key);
#[unsafe(no_mangle)]
pub extern "C" fn candle_ext_json_get_int(
    json_ptr: *mut CandleObject,
    key_ptr: *mut CandleObject,
) -> i64 {
    let json_str = unsafe { read_string(json_ptr) };
    let key_str = unsafe { read_string(key_ptr) };
    
    match serde_json::from_str::<Value>(&json_str) {
        Ok(Value::Object(map)) => {
            match map.get(&key_str) {
                Some(Value::Number(n)) => n.as_i64().unwrap_or(0),
                _ => 0,
            }
        }
        _ => 0,
    }
}

/// Parse a JSON string and extract a string value by key.  
/// Called from Candle via: ellipsis String jsonGetString(String json, String key);
#[unsafe(no_mangle)]
pub extern "C" fn candle_ext_json_get_string(
    json_ptr: *mut CandleObject,
    key_ptr: *mut CandleObject,
) -> *mut CandleObject {
    let json_str = unsafe { read_string(json_ptr) };
    let key_str = unsafe { read_string(key_ptr) };
    
    match serde_json::from_str::<Value>(&json_str) {
        Ok(Value::Object(map)) => {
            match map.get(&key_str) {
                Some(Value::String(s)) => {
                    unsafe { candle_rt_string_from_utf8(s.as_ptr(), s.len()) }
                }
                _ => std::ptr::null_mut(),
            }
        }
        _ => std::ptr::null_mut(),
    }
}

// Helper: read a Candle String object into a Rust String
unsafe fn read_string(ptr: *mut CandleObject) -> String {
    if ptr.is_null() {
        return String::new();
    }
    unsafe {
        let obj = &*ptr;
        match &obj.payload {
            ObjectPayload::String(chars) => {
                String::from_utf8_lossy(chars).into_owned()
            }
            _ => String::new(),
        }
    }
}



