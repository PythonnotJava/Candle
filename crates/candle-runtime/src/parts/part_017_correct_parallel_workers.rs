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
/// (first writer wins). A nonzero error tells the remaining workers to stop
/// pulling new iterations. After `join` the starter thread re-raises it as its
/// own pending exception, which lets `try { parallel for ... } catch` work
/// instead of aborting the process.
struct ParallelFailure {
    error: AtomicUsize,
}

impl ParallelFailure {
    fn new() -> Self {
        Self {
            error: AtomicUsize::new(0),
        }
    }

    /// Take the calling worker's pending exception (if any) into `self`.
    fn record(&self) {
        let taken = candle_rt_exception_take();
        if taken.is_null() {
            return;
        }
        if self
            .error
            .compare_exchange(0, taken as usize, Ordering::AcqRel, Ordering::Relaxed)
            .is_ok()
        {
            // Until this worker parks or exits, no collection can run. Publish
            // the error as a root before either can happen.
            heap().lock().unwrap().parallel_errors.push(taken as usize);
        }
    }

    fn is_cancelled(&self) -> bool {
        self.error.load(Ordering::Acquire) != 0
    }

    /// Re-raise the recorded exception on the calling (starter) thread.
    fn propagate(&self) {
        let value = self.error.load(Ordering::Acquire);
        if value != 0 {
            let _running = RUNNING_WORKERS.lock().unwrap();
            candle_rt_exception_set(value as *mut CandleObject);
            let mut heap = heap().lock().unwrap();
            if let Some(index) = heap.parallel_errors.iter().position(|&p| p == value) {
                heap.parallel_errors.swap_remove(index);
            }
        }
    }
}

fn parallel_workers_for(work_items: usize) -> usize {
    if work_items <= 1 {
        return 1;
    }
    // Avoid opening and parsing candle.json for every short parallel loop.
    // Expire the per-caller cache so that long-running programs still observe
    // configuration changes. No lock is needed on the hot path.
    thread_local! {
        static BUDGET: std::cell::Cell<Option<(Instant, usize)>> = const { std::cell::Cell::new(None) };
    }
    BUDGET.with(|slot| {
        if let Some((read_at, limit)) = slot.get() {
            if read_at.elapsed() < Duration::from_millis(250) {
                return limit.min(work_items);
            }
        }
        let limit = parallel_worker_limit();
        slot.set(Some((Instant::now(), limit)));
        limit.min(work_items)
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_parallel_abort() -> ! {
    eprintln!("Candle parallel worker failed");
    std::process::abort();
}

// Numeric kernels and Candle workers reuse the same bounded pool. Only
// jobs that cannot call Candle may bypass the GC-aware worker lifecycle.
fn with_parallel_pool<T>(
    workers: usize,
    job: impl FnOnce(&rayon::ThreadPool) -> T,
) -> Option<T> {
    PARALLEL_POOL.with(|slot| {
        let mut pool = slot.try_borrow_mut().ok()?;
        if pool.as_ref().map(|p| p.current_num_threads()) != Some(workers) {
            *pool = Some(rayon::ThreadPoolBuilder::new().num_threads(workers).build().ok()?);
        }
        Some(job(pool.as_ref()?))
    })
}

/// All backends use one worker lifecycle and exception hand-off. A broadcast
/// executes exactly one job per dedicated thread, preserving cyclic scheduling.
fn run_parallel_team<T: Send>(
    workers: usize,
    run: impl Fn(usize, &ParallelFailure) -> T + Sync,
) -> Option<Vec<T>> {
    let region = ParallelRegionGuard::enter();
    let failure = ParallelFailure::new();
    #[cfg(feature = "devtools")]
    let team = devtools::team(workers);
    let job = |index| {
        #[cfg(feature = "devtools")]
        let _duration = devtools::worker(team.id(), index);
        let _worker = WorkerGuard::enter();
        run(index, &failure)
    };
    let results = if workers == 1 && !candle_rt_exception_has() {
        Some(vec![job(0)])
    } else if region.nested {
        // Do not queue a nested broadcast behind its own waiting parent.
        std::thread::scope(|scope| {
            let handles: Vec<_> = (0..workers)
                .map(|index| scope.spawn(move || job(index)))
                .collect();
            handles.into_iter().map(|h| h.join().ok()).collect()
        })
    } else {
        with_parallel_pool(workers, |pool| pool.broadcast(|ctx| job(ctx.index())))
    };
    failure.propagate();
    results
}

fn parallel_run_with_workers(tasks: &[(usize, usize)], workers: usize) -> bool {
    if tasks.is_empty() {
        return true;
    }
    let workers = workers.min(tasks.len()).max(1);
    let next = AtomicUsize::new(0);
    run_parallel_team(workers, |_, failure| {
        loop {
            safepoint_barrier_poll();
            if failure.is_cancelled() {
                break;
            }
            let index = next.fetch_add(1, Ordering::Relaxed);
            let Some(&(address, environment)) = tasks.get(index) else {
                break;
            };
            let function: unsafe extern "C" fn(*mut CandleObject) =
                unsafe { std::mem::transmute(address) };
            #[cfg(feature = "devtools")]
            let _task = devtools::scope("Section", index as i64, 0);
            unsafe { function(environment as *mut CandleObject) };
            if candle_rt_exception_has() {
                failure.record();
                break;
            }
        }
    })
    .is_some()
}

/// Executes Candle task closures concurrently and joins them.
///
/// `tasks[i]` is the lifted task function (taking the closure environment as
/// its first parameter) and `environments[i]` the closure object built in the
/// calling frame — `null` when that section captured nothing.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_rt_parallel_run(
    tasks: *const *const c_void,
    environments: *const *const c_void,
    count: i64,
) -> bool {
    let Some(tasks) = (unsafe { section_tasks(tasks, environments, count) }) else {
        return false;
    };
    parallel_run_with_workers(&tasks, parallel_workers_for(tasks.len()))
}

unsafe fn section_tasks(
    tasks: *const *const c_void,
    environments: *const *const c_void,
    count: i64,
) -> Option<Vec<(usize, usize)>> {
    if tasks.is_null() || environments.is_null() {
        return None;
    }
    let count = usize::try_from(count).ok()?;
    // SAFETY: generated code passes arrays containing exactly `count` entries.
    let code = unsafe { slice::from_raw_parts(tasks, count) };
    let envs = unsafe { slice::from_raw_parts(environments, count) };
    let tasks: Vec<(usize, usize)> = code
        .iter()
        .zip(envs.iter())
        .map(|(task, environment)| (*task as usize, *environment as usize))
        .collect();
    Some(tasks)
}

fn parallel_range_len(start: i64, end: i64) -> usize {
    if start >= end {
        return 0;
    }
    usize::try_from(start.abs_diff(end)).unwrap_or(usize::MAX)
}

/// Use checked iterator advancement at i64::MAX. Each worker starts in
/// range since workers is bounded by the unsigned length.
fn parallel_for_with_workers(task: usize, start: i64, end: i64, workers: usize) -> bool {
    if task == 0 || start >= end {
        return task != 0;
    }
    let workers = workers.min(parallel_range_len(start, end)).max(1);
    let function: unsafe extern "C" fn(i64) = unsafe { std::mem::transmute(task) };
    run_parallel_team(workers, |worker, failure| {
        // One span per worker, never one probe per loop iteration.
        #[cfg(feature = "devtools")]
        let _stride = devtools::scope("Stride", start + worker as i64, workers as i64);
        for index in (start + worker as i64..end).step_by(workers) {
            if failure.is_cancelled() {
                break;
            }
            unsafe { function(index) };
            if candle_rt_exception_has() {
                failure.record();
                break;
            }
            safepoint_barrier_poll();
        }
    })
    .is_some()
}

fn parallel_for_reduce_add_with_workers(
    task: usize,
    start: i64,
    end: i64,
    workers: usize,
) -> Option<i64> {
    parallel_for_reduce_with_workers(task, start, end, workers, 0)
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
        parallel_workers_for(parallel_range_len(start, end)),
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
        parallel_workers_for(parallel_range_len(start, end)),
        op,
    ) else {
        return false;
    };
    // SAFETY: generated code passes a valid stack slot that remains live until join completes.
    unsafe { output.write(total) };
    true
}

fn parallel_for_reduce_with_workers(
    task: usize,
    start: i64,
    end: i64,
    workers: usize,
    op: i64,
) -> Option<i64> {
    if task == 0 {
        return None;
    }
    let callback: unsafe extern "C" fn(i64) -> i64 = unsafe { std::mem::transmute(task) };
    let function = |index| unsafe { callback(index) };
    // Select the operation once, outside both hot loops.
    match op {
        1 => parallel_fold(function, start, end, workers, 1, i64::wrapping_mul),
        2 => parallel_fold(function, start, end, workers, i64::MAX, i64::min),
        3 => parallel_fold(function, start, end, workers, i64::MIN, i64::max),
        _ => parallel_fold(function, start, end, workers, 0, i64::wrapping_add),
    }
}

// The task and its GC-rooted environment stay live in the starter until
// the synchronous join. Do not publish partial results after a throw.
macro_rules! captured_reduction {
    ($name:ident, $ty:ty, $add:expr, $sub:expr, $mul:expr, $upper:expr, $lower:expr) => {
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn $name(
            task: *const c_void,
            environment: *mut CandleObject,
            start: i64,
            end: i64,
            target: *mut $ty,
            op: i64,
        ) -> bool {
            if task.is_null() || target.is_null() { return false; }
            if start >= end { return true; }
            let workers = parallel_workers_for(parallel_range_len(start, end));
            let callback: unsafe extern "C" fn(*mut CandleObject, i64) -> $ty =
                unsafe { std::mem::transmute(task) };
            let env = environment as usize;
            let map = |i| unsafe { callback(env as *mut CandleObject, i) };
            let min = |a: $ty, b: $ty| if b < a { b } else { a };
            let max = |a: $ty, b: $ty| if b > a { b } else { a };
            let initial = unsafe { target.read() };
            let total = match op {
                0 | 4 => parallel_fold(map, start, end, workers, 0 as $ty, $add)
                    .map(|sum| if op == 4 { ($sub)(initial, sum) } else { ($add)(initial, sum) }),
                1 => parallel_fold(map, start, end, workers, 1 as $ty, $mul)
                    .map(|prod| ($mul)(initial, prod)),
                2 => parallel_fold(map, start, end, workers, $upper, min)
                    .map(|best| min(initial, best)),
                3 => parallel_fold(map, start, end, workers, $lower, max)
                    .map(|best| max(initial, best)),
                _ => return false,
            };
            let Some(total) = total else { return false; };
            if !candle_rt_exception_has() {
                unsafe { target.write(total) };
            }
            true
        }
    };
}

captured_reduction!(candle_rt_parallel_fold_double, f64,
    |a, b| a + b, |a, b| a - b, |a, b| a * b, f64::INFINITY, f64::NEG_INFINITY);
captured_reduction!(candle_rt_parallel_fold_int, i64,
    i64::wrapping_add, i64::wrapping_sub, i64::wrapping_mul, i64::MAX, i64::MIN);

fn parallel_fold<T: Send + Copy + Sync>(
    function: impl Fn(i64) -> T + Sync,
    start: i64,
    end: i64,
    workers: usize,
    identity: T,
    combine: impl Fn(T, T) -> T + Sync,
) -> Option<T> {
    if start >= end {
        return Some(identity);
    }
    let workers = workers.min(parallel_range_len(start, end)).max(1);
    let subtotals = run_parallel_team(workers, |worker, failure| {
        // Contiguous partitions keep each array page on one worker. Avoid
        // overflowing signed subtraction even for a range crossing zero.
        let len = start.abs_diff(end);
        let span = len / workers as u64;
        let extra = len % workers as u64;
        let rank = worker as u64;
        let lo = start.saturating_add_unsigned(rank * span + rank.min(extra));
        let hi = lo.saturating_add_unsigned(span + u64::from(rank < extra));
        #[cfg(feature = "devtools")]
        let _range = devtools::scope("Range", lo, hi);
        let mut subtotal = identity;
        for index in lo..hi {
            if failure.is_cancelled() {
                break;
            }
            let contribution = function(index);
            if candle_rt_exception_has() {
                failure.record();
                break;
            }
            subtotal = combine(subtotal, contribution);
            safepoint_barrier_poll();
        }
        subtotal
    })?;
    Some(subtotals.into_iter().fold(identity, combine))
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
        parallel_workers_for(parallel_range_len(start, end)),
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

unsafe fn parallel_closure(closure: *mut CandleObject) -> Result<usize, &'static str> {
    match &closure.as_ref().ok_or("Missing parallel callback")?.payload {
        ObjectPayload::Closure { function, .. } if !function.is_null() => Ok(*function as usize),
        _ => Err("Invalid parallel callback"),
    }
}

// Poll only on registered workers. The compiler roots the closure and its
// captured objects for the entire call. Stop immediately on a thrown error.
#[inline]
fn parallel_callback_stopped(i: usize, failure: Option<&ParallelFailure>) -> bool {
    if candle_rt_exception_has() {
        if let Some(failure) = failure {
            failure.record();
        }
        return true;
    }
    if i % 256 == 255 {
        if IN_WORKER.get() {
            safepoint_barrier_poll();
        }
        return failure.is_some_and(ParallelFailure::is_cancelled);
    }
    false
}
