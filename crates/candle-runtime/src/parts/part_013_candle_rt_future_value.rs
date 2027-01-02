#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_future_value(future: *mut CandleObject) -> u64 {
    if future.is_null() {
        return 0;
    }
    match unsafe { &*future }.payload.as_future() {
        Some(FutureData {
            state: FutureState::Completed,
            value,
            ..
        }) => *value,
        _ => 0,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_future_error(future: *mut CandleObject) -> *mut CandleObject {
    if future.is_null() {
        return ptr::null_mut();
    }
    match unsafe { &*future }.payload.as_future() {
        Some(FutureData {
            state: FutureState::Failed,
            error,
            ..
        }) => *error,
        _ => ptr::null_mut(),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_future_then(
    future: *mut CandleObject,
    resume: unsafe extern "C" fn(*mut CandleObject),
    context: *mut CandleObject,
) -> bool {
    if future.is_null() {
        return false;
    }
    let continuation = Continuation { resume, context };
    match unsafe { &mut *future }.payload.as_future_mut() {
        Some(FutureData {
            state: FutureState::Pending,
            continuations,
            ..
        }) => continuations.push(continuation),
        Some(FutureData { .. }) => scheduler()
            .lock()
            .expect("scheduler lock poisoned")
            .ready
            .push_back(continuation),
        _ => return false,
    }
    true
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_future_delayed(
    future_type_id: u32,
    microseconds: i64,
) -> *mut CandleObject {
    let future = candle_rt_future_new(future_type_id);
    #[cfg(feature = "devtools")]
    devtools::future(future, "Timer", microseconds.max(0));
    let delay = Duration::from_micros(microseconds.max(0) as u64);
    let mut scheduler = scheduler().lock().expect("scheduler lock poisoned");
    let sequence = scheduler.next_timer_sequence;
    scheduler.next_timer_sequence = scheduler.next_timer_sequence.wrapping_add(1);
    scheduler.timers.push(Timer {
        deadline: Instant::now() + delay,
        sequence,
        future,
    });
    future
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_scheduler_run_one() -> bool {
    let continuation = scheduler()
        .lock()
        .expect("scheduler lock poisoned")
        .ready
        .pop_front();
    let Some(continuation) = continuation else {
        return false;
    };
    #[cfg(feature = "devtools")]
    devtools::future(continuation.context, "Resume", 0);
    unsafe {
        (continuation.resume)(continuation.context);
    }
    true
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_scheduler_run() -> i64 {
    let mut count = 0;
    loop {
        if candle_rt_scheduler_run_one() {
            count += 1;
            continue;
        }
        let sleep = {
            let mut scheduler = scheduler().lock().expect("scheduler lock poisoned");
            let now = Instant::now();
            let mut due = Vec::new();
            let mut pending = Vec::new();
            for timer in scheduler.timers.drain(..) {
                if timer.deadline <= now {
                    due.push(timer);
                } else {
                    pending.push(timer);
                }
            }
            due.sort_by_key(|timer| (timer.deadline, timer.sequence));
            scheduler.timers = pending;
            if !due.is_empty() {
                drop(scheduler);
                for timer in due {
                    candle_rt_future_complete(timer.future, 0, false);
                }
                None
            } else {
                scheduler
                    .timers
                    .iter()
                    .map(|timer| timer.deadline.saturating_duration_since(now))
                    .min()
            }
        };
        match sleep {
            Some(duration) => std::thread::sleep(duration),
            None => {
                let scheduler = scheduler().lock().expect("scheduler lock poisoned");
                if scheduler.ready.is_empty() && scheduler.timers.is_empty() {
                    break;
                }
            }
        }
    }
    count
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_scheduler_pending() -> i64 {
    scheduler()
        .lock()
        .expect("scheduler lock poisoned")
        .ready
        .len() as i64
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_stream_new(
    type_id: u32,
    resume: unsafe extern "C" fn(*mut CandleObject),
    close: unsafe extern "C" fn(*mut CandleObject),
    slot_count: i64,
    reference_mask: u64,
) -> *mut CandleObject {
    heap().lock().expect("heap poisoned").allocate(
        ObjectPayload::Stream(Box::new(StreamData {
            state: StreamState::Idle,
            resume,
            close,
            suspend_state: 0,
            current: 0,
            current_is_reference: false,
            error: ptr::null_mut(),
            next_request: ptr::null_mut(),
            awaiting: ptr::null_mut(),
            slots: vec![0; slot_count.max(0) as usize],
            reference_mask,
        })),
        type_id,
    )
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_stream_state(stream: *mut CandleObject) -> i64 {
    match unsafe { &*stream }.payload.as_stream() {
        Some(StreamData { state, .. }) => *state as i64,
        _ => -1,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_stream_resume_state(stream: *mut CandleObject) -> i64 {
    match unsafe { &*stream }.payload.as_stream() {
        Some(StreamData { suspend_state, .. }) => *suspend_state,
        _ => -1,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_stream_get_slot(stream: *mut CandleObject, index: i64) -> u64 {
    match unsafe { &*stream }.payload.as_stream() {
        Some(StreamData { slots, .. }) => slots.get(index as usize).copied().unwrap_or(0),
        _ => 0,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_stream_set_slot(stream: *mut CandleObject, index: i64, value: u64) {
    if let Some(StreamData { slots, .. }) = unsafe { &mut *stream }.payload.as_stream_mut() {
        if let Some(slot) = slots.get_mut(index as usize) {
            *slot = value;
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_stream_awaited(stream: *mut CandleObject) -> *mut CandleObject {
    match unsafe { &*stream }.payload.as_stream() {
        Some(StreamData { awaiting, .. }) => *awaiting,
        _ => ptr::null_mut(),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_stream_suspend(
    stream: *mut CandleObject,
    awaited: *mut CandleObject,
    next_state: i64,
) -> bool {
    let resume = match unsafe { &mut *stream }.payload.as_stream_mut() {
        Some(StreamData {
            state: StreamState::Running,
            resume,
            suspend_state,
            awaiting,
            ..
        }) => {
            *suspend_state = next_state;
            *awaiting = awaited;
            *resume
        }
        _ => return false,
    };
    candle_rt_future_then(awaited, resume, stream)
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_stream_request_next(
    stream: *mut CandleObject,
    future_type_id: u32,
) -> *mut CandleObject {
    if stream.is_null() {
        return ptr::null_mut();
    }
    let request = candle_rt_async_future_new(future_type_id, stream_request_noop, 0, 0);
    let resume = match unsafe { &mut *stream }.payload.as_stream_mut() {
        Some(StreamData {
            state: StreamState::Idle,
            resume,
            next_request,
            ..
        }) => {
            *next_request = request;
            *resume
        }
        Some(StreamData {
            state: StreamState::Completed | StreamState::Cancelled,
            ..
        }) => {
            candle_rt_future_complete(request, 0, false);
            return request;
        }
        Some(StreamData {
            state: StreamState::Failed,
            error,
            ..
        }) => {
            candle_rt_future_fail(request, *error);
            return request;
        }
        Some(StreamData { .. }) => {
            set_typed_exception(
                TYPE_STATE_ERROR,
                "stream already has a pending next request",
            );
            return ptr::null_mut();
        }
        _ => return ptr::null_mut(),
    };
    if let Some(StreamData { state, .. }) = unsafe { &mut *stream }.payload.as_stream_mut() {
        *state = StreamState::Running;
    }
    scheduler()
        .lock()
        .expect("scheduler lock poisoned")
        .ready
        .push_back(Continuation {
            resume,
            context: stream,
        });
    request
}

unsafe extern "C" fn stream_request_noop(_: *mut CandleObject) {}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_stream_yield(
    stream: *mut CandleObject,
    value: u64,
    value_is_reference: bool,
    next_state: i64,
) -> bool {
    let request = match unsafe { &mut *stream }.payload.as_stream_mut() {
        Some(StreamData {
            state,
            current,
            current_is_reference,
            suspend_state,
            next_request,
            ..
        }) if *state == StreamState::Running => {
            *current = value;
            *current_is_reference = value_is_reference;
            *suspend_state = next_state;
            *state = StreamState::ValueReady;
            std::mem::replace(next_request, ptr::null_mut())
        }
        _ => return false,
    };
    candle_rt_future_complete(request, 1, false)
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_stream_current(stream: *mut CandleObject) -> u64 {
    match unsafe { &mut *stream }.payload.as_stream_mut() {
        Some(StreamData {
            state: StreamState::ValueReady,
            current,
            ..
        }) => {
            let value = *current;
            if let Some(StreamData {
                state,
                current,
                current_is_reference,
                ..
            }) = unsafe { &mut *stream }.payload.as_stream_mut()
            {
                *state = StreamState::Idle;
                *current = 0;
                *current_is_reference = false;
            }
            value
        }
        _ => 0,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_stream_complete(stream: *mut CandleObject) -> bool {
    let request = match unsafe { &mut *stream }.payload.as_stream_mut() {
        Some(StreamData {
            state,
            current,
            current_is_reference,
            error,
            next_request,
            awaiting,
            slots,
            reference_mask,
            ..
        }) if !matches!(
            *state,
            StreamState::Completed | StreamState::Failed | StreamState::Cancelled
        ) =>
        {
            *state = StreamState::Completed;
            *current = 0;
            *current_is_reference = false;
            *error = ptr::null_mut();
            *awaiting = ptr::null_mut();
            slots.fill(0);
            *reference_mask = 0;
            std::mem::replace(next_request, ptr::null_mut())
        }
        _ => return false,
    };
    if !request.is_null() {
        candle_rt_future_complete(request, 0, false);
    }
    true
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_stream_fail(
    stream: *mut CandleObject,
    failure: *mut CandleObject,
) -> bool {
    let request = match unsafe { &mut *stream }.payload.as_stream_mut() {
        Some(StreamData {
            state,
            current,
            current_is_reference,
            error,
            next_request,
            awaiting,
            slots,
            reference_mask,
            ..
        }) if !matches!(
            *state,
            StreamState::Completed | StreamState::Failed | StreamState::Cancelled
        ) =>
        {
            *state = StreamState::Failed;
            *current = 0;
            *current_is_reference = false;
            *error = failure;
            *awaiting = ptr::null_mut();
            slots.fill(0);
            *reference_mask = 0;
            std::mem::replace(next_request, ptr::null_mut())
        }
        _ => return false,
    };
    if !request.is_null() {
        candle_rt_future_fail(request, failure);
    }
    true
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_stream_cancel(stream: *mut CandleObject) -> bool {
    let (close, request) = match unsafe { &mut *stream }.payload.as_stream_mut() {
        Some(StreamData {
            state,
            close,
            current,
            current_is_reference,
            error,
            next_request,
            awaiting,
            slots,
            reference_mask,
            ..
        }) if !matches!(
            *state,
            StreamState::Completed | StreamState::Failed | StreamState::Cancelled
        ) =>
        {
            *state = StreamState::Cancelled;
            *current = 0;
            *current_is_reference = false;
            *error = ptr::null_mut();
            *awaiting = ptr::null_mut();
            slots.fill(0);
            *reference_mask = 0;
            (*close, std::mem::replace(next_request, ptr::null_mut()))
        }
        _ => return false,
    };
    if !request.is_null() {
        candle_rt_future_complete(request, 0, false);
    }
    unsafe { close(stream) };
    true
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_generator_new(
    type_id: u32,
    resume: unsafe extern "C" fn(*mut CandleObject) -> bool,
    close: unsafe extern "C" fn(*mut CandleObject) -> bool,
    slot_count: i64,
    reference_mask: u64,
) -> *mut CandleObject {
    heap().lock().expect("heap poisoned").allocate(
        ObjectPayload::Generator(Box::new(GeneratorData {
            resume,
            close,
            state: 0,
            current: 0,
            current_is_reference: false,
            slots: vec![0; slot_count.max(0) as usize],
            reference_mask,
        })),
        type_id,
    )
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_generator_move_next(generator: *mut CandleObject) -> bool {
    if generator.is_null() {
        return false;
    }
    let resume = match unsafe { &*generator }.payload.as_generator() {
        Some(GeneratorData { resume, .. }) => *resume,
        _ => return false,
    };
    unsafe { resume(generator) }
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_generator_close(generator: *mut CandleObject) -> bool {
    if generator.is_null() {
        return false;
    }
    let (close, state) = match unsafe { &*generator }.payload.as_generator() {
        Some(GeneratorData { close, state, .. }) => (*close, *state),
        _ => return false,
    };
    if state < 0 {
        return false;
    }
    // The close entry dispatches directly to cleanup for the suspended state;
    // it must never resume ordinary generator body code.
    unsafe { close(generator) }
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_generator_state(generator: *mut CandleObject) -> i64 {
    match unsafe { &*generator }.payload.as_generator() {
        Some(GeneratorData { state, .. }) => *state,
        _ => -1,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_generator_set_state(generator: *mut CandleObject, state: i64) {
    if let Some(GeneratorData { state: slot, .. }) = unsafe { &mut *generator }.payload.as_generator_mut() {
        *slot = state;
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_generator_get_slot(generator: *mut CandleObject, index: i64) -> u64 {
    match unsafe { &*generator }.payload.as_generator() {
        Some(GeneratorData { slots, .. }) => slots.get(index as usize).copied().unwrap_or(0),
        _ => 0,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_generator_set_slot(
    generator: *mut CandleObject,
    index: i64,
    value: u64,
) {
    if let Some(GeneratorData { slots, .. }) = unsafe { &mut *generator }.payload.as_generator_mut() {
        if let Some(slot) = slots.get_mut(index as usize) {
            *slot = value;
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_generator_current(generator: *mut CandleObject) -> u64 {
    match unsafe { &*generator }.payload.as_generator() {
        Some(GeneratorData { current, .. }) => *current,
        _ => 0,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_generator_yield(
    generator: *mut CandleObject,
    value: u64,
    value_is_reference: bool,
    next_state: i64,
) -> bool {
    if let Some(GeneratorData {
        current,
        current_is_reference,
        state,
        ..
    }) = unsafe { &mut *generator }.payload.as_generator_mut()
    {
        *current = value;
        *current_is_reference = value_is_reference;
        *state = next_state;
        true
    } else {
        false
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_generator_complete(generator: *mut CandleObject) -> bool {
    if let Some(GeneratorData {
        state,
        current,
        current_is_reference,
        slots,
        reference_mask,
        ..
    }) = unsafe { &mut *generator }.payload.as_generator_mut()
    {
        *state = -1;
        *current = 0;
        *current_is_reference = false;
        slots.fill(0);
        *reference_mask = 0;
    }
    false
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_cell_new(value: u64, value_is_reference: bool) -> *mut CandleObject {
    heap().lock().expect("heap poisoned").allocate(
        ObjectPayload::Cell {
            value,
            value_is_reference,
        },
        3,
    )
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_rt_cell_get(cell: *mut CandleObject) -> u64 {
    if cell.is_null() {
        return 0;
    }
    match &unsafe { &*cell }.payload {
        ObjectPayload::Cell { value, .. } => *value,
        _ => 0,
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_rt_cell_set(cell: *mut CandleObject, value: u64) {
    if cell.is_null() {
        return;
    }
    if let ObjectPayload::Cell { value: slot, .. } = &mut unsafe { &mut *cell }.payload {
        *slot = value;
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_closure_new(
    function: *const c_void,
    capture_count: usize,
    reference_mask: u64,
) -> *mut CandleObject {
    heap().lock().expect("heap poisoned").allocate(
        ObjectPayload::Closure {
            function,
            captures: Slots::zeroed(capture_count),
            reference_mask,
        },
        3,
    )
}

/// 调用了一个值为 null 的函数值（`void Function()?` 未赋值就调用）。
/// 这里必须让进程失败，而不是继续执行：调用 null 是指针跳跃，本来就不可恢复。
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_null_function_call() -> ! {
    eprintln!("candle runtime error: cannot call a null function value");
    std::process::abort()
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_rt_closure_function(closure: *mut CandleObject) -> *const c_void {
    if closure.is_null() {
        return ptr::null();
    }
    match &unsafe { &*closure }.payload {
        ObjectPayload::Closure { function, .. } => *function,
        _ => ptr::null(),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_rt_closure_get(closure: *mut CandleObject, index: usize) -> u64 {
    if closure.is_null() {
        return 0;
    }
    match &unsafe { &*closure }.payload {
        ObjectPayload::Closure { captures, .. } => captures.get(index).copied().unwrap_or(0),
        _ => 0,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_rt_closure_set(
    closure: *mut CandleObject,
    index: usize,
    value: u64,
) {
    if closure.is_null() {
        return;
    }
    if let ObjectPayload::Closure { captures, .. } = &mut unsafe { &mut *closure }.payload {
        if let Some(slot) = captures.get_mut(index) {
            *slot = value;
        }
    }
}

/// Raw function pointer of a closure object. The GUI toolkit only needs to
/// call back into Candle; it never inspects captures, so one word is enough.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_rt_closure_code(closure: *mut CandleObject) -> *const c_void {
    if closure.is_null() {
        return ptr::null();
    }
    match &unsafe { &*closure }.payload {
        ObjectPayload::Closure { function, .. } => *function,
        _ => ptr::null(),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_object_new(
    type_id: u32,
    field_count: usize,
    reference_mask: u64,
) -> *mut CandleObject {
    heap().lock().expect("Candle heap lock poisoned").allocate(
        ObjectPayload::Instance {
            fields: (0..field_count).map(|_| FieldWord::new(0)).collect(),
            reference_mask,
        },
        type_id,
    )
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_rt_object_get_i64(object: *mut CandleObject, index: usize) -> i64 {
    instance_field(object, index).unwrap_or(0) as i64
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_rt_object_set_i64(
    object: *mut CandleObject,
    index: usize,
    value: i64,
) {
    set_instance_field(object, index, value as u64);
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_rt_object_get_f64(object: *mut CandleObject, index: usize) -> f64 {
    f64::from_bits(instance_field(object, index).unwrap_or(0))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_rt_object_set_f64(
    object: *mut CandleObject,
    index: usize,
    value: f64,
) {
    set_instance_field(object, index, value.to_bits());
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_rt_object_get_ref(
    object: *mut CandleObject,
    index: usize,
) -> *mut CandleObject {
    instance_field(object, index).unwrap_or(0) as usize as *mut CandleObject
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_rt_object_set_ref(
    object: *mut CandleObject,
    index: usize,
    value: *mut CandleObject,
) {
    set_instance_field(object, index, value as usize as u64);
}

// Each worker remembers a bounded number of validated field slices. Owning
// the slice keeps cached storage valid across shutdown. Epoch checks prevent
// stale hits after GC, including allocator reuse of an object's address.
// Cached slices store only words. They are never GC roots.
static FIELD_EPOCH: AtomicUsize = AtomicUsize::new(1);
struct FieldEntry {
    epoch: usize,
    address: usize,
    slots: InstanceFields,
}
thread_local! {
    static FIELD_CACHE: std::cell::RefCell<[Option<FieldEntry>; 32]> =
        const { std::cell::RefCell::new([const { None }; 32]) };
}

#[inline(always)]
fn with_field<T>(object: *mut CandleObject, index: usize, op: impl FnOnce(&FieldWord) -> T) -> Option<T> {
    if object.is_null() { return None; }
    let address = object as usize;
    FIELD_CACHE.with(|cache| {
        let mut entries = cache.borrow_mut();
        let slot = &mut entries[((address >> 4) ^ (address >> 10)) & 31];
        let epoch = FIELD_EPOCH.load(Ordering::Acquire);
        if let Some(hit) = slot.as_ref() {
            if hit.address == address && hit.epoch == epoch {
                return hit.slots.get(index).map(op);
            }
        }
        let guard = heap().lock().expect("Candle heap lock poisoned");
        if !guard.object_set.contains(&address) { return None; }
        // SAFETY: membership and object lifetime are protected by guard.
        let ObjectPayload::Instance { fields, .. } = &unsafe { &*object }.payload else { return None };
        if fields.len() <= 256 {
            *slot = Some(FieldEntry {
                epoch: FIELD_EPOCH.load(Ordering::Acquire),
                address,
                slots: fields.clone(),
            });
        }
        fields.get(index).map(op)
    })
}

#[inline]
fn instance_field(object: *mut CandleObject, index: usize) -> Option<u64> {
    with_field(object, index, |field| field.load(Ordering::Acquire))
}

#[inline]
fn set_instance_field(object: *mut CandleObject, index: usize, value: u64) {
    with_field(object, index, |field| field.store(value, Ordering::Release));
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_rt_type_register(
    id: u32,
    parent_id: u32,
    data: *const u8,
    length: usize,
) {
    if data.is_null() && length != 0 {
        return;
    }
    let name = if length == 0 {
        Vec::new()
    } else {
        unsafe { slice::from_raw_parts(data, length) }.to_vec()
    };
    type_registry()
        .lock()
        .expect("Candle type registry lock poisoned")
        .entry(id)
        .or_insert((parent_id, name));
}

fn type_registry() -> &'static Mutex<std::collections::HashMap<u32, (u32, Vec<u8>)>> {
    static REGISTRY: OnceLock<Mutex<std::collections::HashMap<u32, (u32, Vec<u8>)>>> =
        OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(std::collections::HashMap::new()))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_object_hash(value: *mut CandleObject) -> i64 {
    let mut bits = value as usize as u64;
    bits ^= bits >> 30;
    bits = bits.wrapping_mul(0xbf58476d1ce4e5b9);
    bits ^= bits >> 27;
    bits = bits.wrapping_mul(0x94d049bb133111eb);
    (bits ^ (bits >> 31)) as i64
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_type_of(value: *mut CandleObject) -> *mut CandleObject {
    let represented_id = candle_rt_object_type(value);
    let (parent_id, name) = type_registry()
        .lock()
        .expect("Candle type registry lock poisoned")
        .get(&represented_id)
        .cloned()
        .unwrap_or((0, b"null".to_vec()));
    heap().lock().expect("Candle heap lock poisoned").allocate(
        ObjectPayload::Type {
            represented_id,
            name,
            parent_id,
        },
        TYPE_TYPE,
    )
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_type_id(value: *mut CandleObject) -> i64 {
    if value.is_null() {
        return 0;
    }
    match &unsafe { &*value }.payload {
        ObjectPayload::Type { represented_id, .. } => *represented_id as i64,
        _ => unsafe { (*value).type_id as i64 },
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_type_parent_object(value: *mut CandleObject) -> *mut CandleObject {
    if value.is_null() {
        return ptr::null_mut();
    }
    let parent_id = match &unsafe { &*value }.payload {
        ObjectPayload::Type { parent_id, .. } => *parent_id,
        _ => return ptr::null_mut(),
    };
    if parent_id == 0 {
        return ptr::null_mut();
    }
    let (grandparent_id, name) = type_registry()
        .lock()
        .expect("Candle type registry lock poisoned")
        .get(&parent_id)
        .cloned()
        .unwrap_or((0, Vec::new()));
    heap().lock().expect("Candle heap lock poisoned").allocate(
        ObjectPayload::Type {
            represented_id: parent_id,
            name,
            parent_id: grandparent_id,
        },
        TYPE_TYPE,
    )
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_type_parent(value: *mut CandleObject) -> u32 {
    if value.is_null() {
        return 0;
    }
    match &unsafe { &*value }.payload {
        ObjectPayload::Type { parent_id, .. } => *parent_id,
        _ => 0,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_rt_type_name(value: *mut CandleObject) -> *mut CandleObject {
    if value.is_null() {
        return ptr::null_mut();
    }
    let bytes = match &unsafe { &*value }.payload {
        ObjectPayload::Type { name, .. } => name.clone(),
        _ => return ptr::null_mut(),
    };
    heap()
        .lock()
        .expect("Candle heap lock poisoned")
        .allocate(ObjectPayload::String(bytes.into()), TYPE_STRING)
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_is_subclass(
    child: *mut CandleObject,
    parent: *mut CandleObject,
) -> bool {
    let read = |value: *mut CandleObject| -> Option<u32> {
        if value.is_null() {
            return None;
        }
        match &unsafe { &*value }.payload {
            ObjectPayload::Type { represented_id, .. } => Some(*represented_id),
            _ => None,
        }
    };
    let (Some(mut child_id), Some(parent_id)) = (read(child), read(parent)) else {
        return false;
    };
    let registry = type_registry()
        .lock()
        .expect("Candle type registry lock poisoned");
    loop {
        if child_id == parent_id {
            return true;
        }
        let Some((next, _)) = registry.get(&child_id) else {
            return false;
        };
        if *next == 0 || *next == child_id {
            return false;
        }
        child_id = *next;
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_identical(left: *mut CandleObject, right: *mut CandleObject) -> bool {
    left == right
}
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_chr(value: i64) -> u32 {
    u32::try_from(value)
        .ok()
        .and_then(char::from_u32)
        .map(u32::from)
        .unwrap_or(0xFFFD)
}
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_ord(value: u32) -> i64 {
    value as i64
}

fn with_registration_roots(action: impl FnOnce(&mut Vec<usize>)) {
    if IN_WORKER.get() {
        WORKER_ROOTS.with(|local| {
            let mut local = local.borrow_mut();
            let stack = local.get_or_insert_with(|| {
                let stack = Arc::new(Mutex::new(Vec::new()));
                heap().lock().unwrap().worker_roots.push(Arc::clone(&stack));
                stack
            });
            action(&mut stack.lock().unwrap());
        });
    } else {
        action(&mut heap().lock().expect("Candle heap lock poisoned").roots);
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_rt_gc_add_root(slot: *mut *mut CandleObject) {
    if !slot.is_null() {
        let address = slot as usize;
        with_registration_roots(|slots| {
            if !slots.contains(&address) {
                slots.push(address);
            }
        });
    }
}

/// Publish a fresh alloca containing `count` null-initialized root slots.
/// Only the compiler may use this entry point: each live frame is disjoint,
/// so unlike arbitrary roots its slots never need linear duplicate searches.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_rt_gc_add_frame(base: *mut *mut CandleObject, count: usize) {
    if base.is_null() || count == 0 {
        return;
    }
    with_registration_roots(|slots| {
        slots.extend((0..count).map(|i| base.wrapping_add(i) as usize));
    });
}

/// Retire exactly this invocation's slots, including on exceptional returns.
/// A newly registered TLS exception root or a swap-remove may have disturbed
/// the expected suffix. In that case preserve all unrelated registrations.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_rt_gc_remove_frame(base: *mut *mut CandleObject, count: usize) {
    if base.is_null() || count == 0 {
        return;
    }
    with_registration_roots(|slots| {
        if slots.len() >= count {
            let start = slots.len() - count;
            if slots[start..].iter().enumerate().all(|(i, &address)| address == base.wrapping_add(i) as usize) {
                slots.truncate(start);
                return;
            }
        }
        let range = (base as usize)..(base.wrapping_add(count) as usize);
        slots.retain(|address| !range.contains(address));
    });
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_rt_gc_remove_root(slot: *mut *mut CandleObject) {
    let address = slot as usize;
    if IN_WORKER.get() && WORKER_ROOTS.with(|local| {
            if let Some(stack) = local.borrow().as_ref() {
                let mut slots = stack.lock().unwrap();
                if let Some(index) = slots.iter().rposition(|&root| root == address) {
                    slots.swap_remove(index);
                    return true;
                }
            }
            false
        }) {
        return;
    }
    // Exception slots are registered directly in the global list, including
    // those owned by workers. They can outlive a particular worker job.
    let mut heap = heap().lock().expect("Candle heap lock poisoned");
    if let Some(index) = heap.roots.iter().rposition(|root| *root == address) {
        heap.roots.swap_remove(index);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_gc_set_stress(enabled: bool) {
    heap().lock().expect("Candle heap lock poisoned").stress = enabled;
}

/// Number of registered GC roots.
///
/// A root is a stack slot the generated code published with
/// `candle_rt_gc_add_root`. If this number keeps growing while a program runs,
/// roots are being registered but not removed — and every one of them pins the
/// objects it points at, which is the difference between "the collector runs"
/// and "the collector frees something".
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_gc_root_count() -> usize {
    let heap = heap().lock().expect("Candle heap lock poisoned");
    heap.roots.len() + heap.worker_roots.iter().map(|s| s.lock().unwrap().len()).sum::<usize>()
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_gc_collect() -> usize {
    let mut heap = heap().lock().expect("Candle heap lock poisoned");
    if parallel_region_active() {
        // A worker may have a managed pointer between allocation and root publication.
        GC_SAFEPOINT_REQUESTED.store(true, Ordering::Release);
        return 0;
    }
    // SAFETY: root lifetime is maintained by generated add/remove calls.
    unsafe { heap.collect() }
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_gc_live_objects() -> usize {
    heap()
        .lock()
        .expect("Candle heap lock poisoned")
        .objects
        .len()
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_gc_allocation_count() -> u64 {
    heap()
        .lock()
        .expect("Candle heap lock poisoned")
        .allocations
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_gc_collection_count() -> u64 {
    heap()
        .lock()
        .expect("Candle heap lock poisoned")
        .collections
}

fn managed_string_bytes(value: *mut CandleObject) -> Option<Vec<u8>> {
    if value.is_null() {
        return None;
    }
    match &unsafe { &*value }.payload {
        ObjectPayload::String(bytes) => Some(bytes.to_vec()),
        _ => None,
    }
}
