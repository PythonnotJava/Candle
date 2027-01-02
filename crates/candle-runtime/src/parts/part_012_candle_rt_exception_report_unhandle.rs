#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_rt_exception_report_unhandled() {
    let value = candle_rt_exception_take();
    if value.is_null() {
        return;
    }
    let type_id = unsafe { (*value).type_id };
    let type_name = type_registry()
        .lock()
        .expect("type registry poisoned")
        .get(&type_id)
        .map(|(_, name)| String::from_utf8_lossy(name).into_owned())
        .unwrap_or_else(|| "exception".into());
    eprint!("Unhandled {type_name}: ");
    unsafe {
        candle_rt_print_exception(value);
    }
}

// --- Per-thread pending exception ---
//
// A Candle `throw` inside a parallel task must not clobber the exception of
// the thread that started the parallel region, and two workers throwing at the
// same time must not lose one another's error. So the pending exception lives
// in a thread-local slot instead of a process-wide mutex.
//
// Register the TLS slot on set, remove it on take. The common check for
// a pending exception never has to acquire the heap lock.
struct PendingExceptionSlot {
    value: std::cell::Cell<*mut CandleObject>,
    registered: std::cell::Cell<bool>,
}

/// 线程退出时把自己注册的 GC 根注销掉。
///
/// `pending_exception()` 把本线程 TLS 槽的地址推进 `heap.roots`。
/// 如果线程带着未消费的异常退出，仍要在释放 TLS 之前注销根。
/// 线程一退出，TLS 块就被系统释放 —— 那个地址成了悬空指针。等
/// `ParallelRegionGuard::drop`（或下一次分配）做收集时，
/// `collect()` 会 `std::ptr::read(root_address)` 去读它 → 访问冲突
/// （实测：`examples/parallel_gc_stress.candle` 约 50% 崩在 0xC0000005）。
impl Drop for PendingExceptionSlot {
    fn drop(&mut self) {
        if self.registered.get() {
            // 不 panic：线程退出路径上再抛异常会直接终止进程。
            if let Ok(mut heap) = heap().lock() {
                let address = self.value.as_ptr() as usize;
                if let Some(index) = heap.roots.iter().rposition(|root| *root == address) {
                    heap.roots.swap_remove(index);
                }
            }
        }
    }
}

thread_local! {
    static PENDING_EXCEPTION: PendingExceptionSlot = const {
        PendingExceptionSlot {
            value: std::cell::Cell::new(std::ptr::null_mut()),
            registered: std::cell::Cell::new(false),
        }
    };
}

/// Address of the calling thread's pending-exception slot. Registers the slot
/// as a GC root on first use (cheap afterwards: one thread-local bool check).
fn pending_exception() -> *mut *mut CandleObject {
    PENDING_EXCEPTION.with(|slot| {
        let address = slot.value.as_ptr();
        if !slot.registered.get() {
            slot.registered.set(true);
            let mut heap = heap().lock().expect("Candle heap lock poisoned");
            heap.roots.push(address as usize);
        }
        address
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_exception_set(value: *mut CandleObject) {
    // SAFETY: `pending_exception` returns this thread's live TLS slot.
    unsafe { *pending_exception() = value };
}
// ---------------------------------------------------------------- OS builtins
//
// Minimal host surface for GUI / agent programs: wall clock, sleep, environment,
// directories, command-line arguments and process exit. Every one of them is a
// plain runtime call (no new syntax), mirroring the existing `chr` / `ord` style.

fn heap_string(text: String) -> *mut CandleObject {
    heap()
        .lock()
        .expect("Candle heap lock poisoned")
        .allocate(ObjectPayload::String(text.into_bytes().into()), TYPE_STRING)
}

fn string_bytes<'a>(value: *mut CandleObject) -> Option<&'a [u8]> {
    if value.is_null() {
        return None;
    }
    match &unsafe { &*value }.payload {
        ObjectPayload::String(bytes) => Some(bytes),
        _ => None,
    }
}

/// Milliseconds since the Unix epoch.
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as i64)
        .unwrap_or(0)
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_sleep(milliseconds: i64) {
    if milliseconds > 0 {
        std::thread::sleep(std::time::Duration::from_millis(milliseconds as u64));
    }
}

/// Returns the variable's value, or the empty string when it is not set.
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_getenv(name: *mut CandleObject) -> *mut CandleObject {
    let value = string_bytes(name)
        .map(|bytes| String::from_utf8_lossy(bytes).into_owned())
        .and_then(|name| std::env::var(name).ok())
        .unwrap_or_default();
    heap_string(value)
}

/// `mkdir -p`: true when the directory exists afterwards.
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_mkdir(path: *mut CandleObject) -> bool {
    let Some(path) = string_bytes(path) else {
        return false;
    };
    let path = String::from_utf8_lossy(path).into_owned();
    std::fs::create_dir_all(path).is_ok()
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_remove(path: *mut CandleObject) -> bool {
    let Some(path) = string_bytes(path) else {
        return false;
    };
    let path = String::from_utf8_lossy(path).into_owned();
    if std::fs::metadata(&path).map(|item| item.is_dir()).unwrap_or(false) {
        std::fs::remove_dir_all(path).is_ok()
    } else {
        std::fs::remove_file(path).is_ok()
    }
}

/// Directory listing, sorted for determinism. `type_id` is the specialized
/// `List__String` class id supplied by the compiler.
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_list_dir(path: *mut CandleObject, type_id: u32) -> *mut CandleObject {
    let mut names: Vec<String> = Vec::new();
    if let Some(path) = string_bytes(path) {
        let path = String::from_utf8_lossy(path).into_owned();
        if let Ok(entries) = std::fs::read_dir(path) {
            for entry in entries.flatten() {
                names.push(entry.file_name().to_string_lossy().into_owned());
            }
        }
    }
    names.sort();
    std_list(names, type_id)
}

/// Command-line arguments (the program path first, like C's `argv[0]`).
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_argv(type_id: u32) -> *mut CandleObject {
    let arguments = std::env::args_os().map(|v| v.to_string_lossy().into_owned()).collect();
    std_list(arguments, type_id)
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_exit(code: i64) -> ! {
    std::process::exit(code as i32)
}

// --------------------------------------------------------------- math builtins
//
// Candle has no `Math` class and no numeric methods on `double`, so the
// primitive transcendentals live here as plain runtime calls.

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_math_sqrt(value: f64) -> f64 {
    value.sqrt()
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_math_exp(value: f64) -> f64 {
    value.exp()
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_math_log(value: f64) -> f64 {
    value.ln()
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_math_sin(value: f64) -> f64 {
    value.sin()
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_math_cos(value: f64) -> f64 {
    value.cos()
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_math_floor(value: f64) -> f64 {
    value.floor()
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_math_ceil(value: f64) -> f64 {
    value.ceil()
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_math_abs(value: f64) -> f64 {
    value.abs()
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_math_pow(base: f64, exponent: f64) -> f64 {
    base.powf(exponent)
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_unimplemented() {
    set_typed_exception(TYPE_UNIMPLEMENTED_ERROR, "unimplemented");
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_int_divide(left: i64, right: i64) -> i64 {
    if right == 0 {
        set_typed_exception(
            TYPE_INTEGER_DIVISION_BY_ZERO_ERROR,
            "integer division by zero",
        );
        return 0;
    }
    match left.checked_div(right) {
        Some(value) => value,
        None => {
            set_typed_exception(TYPE_STATE_ERROR, "integer overflow");
            0
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_int_remainder(left: i64, right: i64) -> i64 {
    if right == 0 {
        set_typed_exception(
            TYPE_INTEGER_DIVISION_BY_ZERO_ERROR,
            "integer remainder by zero",
        );
        return 0;
    }
    match left.checked_rem(right) {
        Some(value) => value,
        None => {
            set_typed_exception(TYPE_STATE_ERROR, "integer overflow");
            0
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_int_pow(left: i64, right: i64) -> i64 {
    if right < 0 || right > u32::MAX as i64 {
        set_typed_exception(
            TYPE_STATE_ERROR,
            "integer exponent must be in 0..=4294967295",
        );
        return 0;
    }
    match left.checked_pow(right as u32) {
        Some(value) => value,
        None => {
            set_typed_exception(TYPE_STATE_ERROR, "integer overflow");
            0
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_int_floordiv(left: i64, right: i64) -> i64 {
    if right == 0 {
        set_typed_exception(
            TYPE_INTEGER_DIVISION_BY_ZERO_ERROR,
            "integer floor division by zero",
        );
        return 0;
    }
    match left.checked_div(right) {
        Some(quotient) => {
            if (left % right != 0) && ((left < 0) != (right < 0)) {
                match quotient.checked_sub(1) {
                    Some(value) => value,
                    None => {
                        set_typed_exception(TYPE_STATE_ERROR, "integer overflow");
                        0
                    }
                }
            } else {
                quotient
            }
        }
        None => {
            set_typed_exception(TYPE_STATE_ERROR, "integer overflow");
            0
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_double_pow(left: f64, right: f64) -> f64 {
    left.powf(right)
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_double_floordiv(left: f64, right: f64) -> f64 {
    (left / right).floor()
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_exception_has() -> bool {
    PENDING_EXCEPTION.with(|slot| !slot.value.get().is_null())
}

/// Stable for this thread's lifetime. Generated code reads the slot in
/// the current native invocation only and never stores its address in a
/// coroutine frame or managed object. Root registration remains lazy.
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_exception_slot() -> *const *mut CandleObject {
    PENDING_EXCEPTION.with(|slot| slot.value.as_ptr().cast_const())
}
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_exception_matches(
    value: *mut CandleObject,
    expected_type: u32,
) -> bool {
    if value.is_null() {
        return false;
    }
    let mut actual = unsafe { (*value).type_id };
    if actual == TYPE_STRING && expected_type == TYPE_STRING {
        return true;
    }
    let registry = type_registry().lock().expect("type registry poisoned");
    loop {
        if actual == expected_type {
            return true;
        }
        let Some((parent, _)) = registry.get(&actual) else {
            return expected_type == 3;
        };
        if *parent == 0 || *parent == actual {
            return false;
        }
        actual = *parent;
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_exception_take() -> *mut CandleObject {
    PENDING_EXCEPTION.with(|slot| {
        let value = slot.value.replace(ptr::null_mut());
        if slot.registered.replace(false) {
            unsafe { candle_rt_gc_remove_root(slot.value.as_ptr()) };
        }
        value
    })
}

fn heap() -> &'static Mutex<Heap> {
    static HEAP: OnceLock<Mutex<Heap>> = OnceLock::new();
    HEAP.get_or_init(|| Mutex::new(Heap::default()))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_rt_string_from_utf8(
    data: *const u8,
    length: usize,
) -> *mut CandleObject {
    if data.is_null() && length != 0 {
        return ptr::null_mut();
    }
    let bytes = if length == 0 {
        ManagedString::from(&[][..])
    } else {
        // SAFETY: generated code supplies a valid constant/allocated byte range.
        ManagedString::from(unsafe { slice::from_raw_parts(data, length) })
    };
    heap()
        .lock()
        .expect("Candle heap lock poisoned")
        .allocate(ObjectPayload::String(bytes), TYPE_STRING)
}

/// `f"{n}"` 之类插值要用：非 String 的值先转成 String。和解释器的
/// `Value::to_string_value` 保持同一套格式化规则（int 十进制、bool true/false、
/// double 同 print 的打印、char 是那个字符）。
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_int_to_string(value: i64) -> *mut CandleObject {
    heap_string(value.to_string())
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_double_to_string(value: f64) -> *mut CandleObject {
    let text = format!("{value}");
    unsafe { candle_rt_string_from_utf8(text.as_ptr(), text.len()) }
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_bool_to_string(value: bool) -> *mut CandleObject {
    let text = if value { "true" } else { "false" };
    unsafe { candle_rt_string_from_utf8(text.as_ptr(), text.len()) }
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_string_equal(
    left: *mut CandleObject,
    right: *mut CandleObject,
) -> bool {
    if left == right {
        return true;
    }
    if left.is_null() || right.is_null() {
        return false;
    }
    match (&unsafe { &*left }.payload, &unsafe { &*right }.payload) {
        (ObjectPayload::String(left), ObjectPayload::String(right)) => left == right,
        _ => false,
    }
}

/// Width in bytes of the UTF-8 sequence introduced by `lead`.
fn utf8_sequence_width(lead: u8) -> usize {
    if lead < 0x80 {
        1
    } else if lead < 0xE0 {
        2
    } else if lead < 0xF0 {
        3
    } else {
        4
    }
}

/// Decode the UTF-8 scalar starting at `byte_pos`, yielding U+FFFD when the
/// sequence is truncated.
fn decode_utf8_scalar(bytes: &[u8], byte_pos: usize) -> u32 {
    let lead = bytes[byte_pos];
    let width = utf8_sequence_width(lead);
    if byte_pos + width > bytes.len() {
        return 0xFFFD;
    }
    let continuation = |offset: usize| (bytes[byte_pos + offset] as u32) & 0x3F;
    match width {
        1 => lead as u32,
        2 => ((lead as u32 & 0x1F) << 6) | continuation(1),
        3 => ((lead as u32 & 0x0F) << 12) | (continuation(1) << 6) | continuation(2),
        _ => {
            ((lead as u32 & 0x07) << 18)
                | (continuation(1) << 12)
                | (continuation(2) << 6)
                | continuation(3)
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_string_length(value: *mut CandleObject) -> i64 {
    if value.is_null() {
        return 0;
    }
    match &unsafe { &*value }.payload {
        ObjectPayload::String(bytes) => bytes.scalar_len() as i64,
        _ => 0,
    }
}

/// Pointer to a Candle `String`'s UTF-8 bytes (no terminator).
///
/// Paired with `candle_rt_string_byte_length`, this lets FFI consumers
/// (the GUI toolkit) read a string without knowing the object layout.
/// Note `candle_rt_string_length` counts *scalar values*, not bytes.
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_string_bytes(value: *mut CandleObject) -> *const u8 {
    if value.is_null() {
        return std::ptr::null();
    }
    match &unsafe { &*value }.payload {
        ObjectPayload::String(bytes) => bytes.as_ptr(),
        _ => std::ptr::null(),
    }
}

/// Byte length of a Candle `String` (UTF-8), not the character count.
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_string_byte_length(value: *mut CandleObject) -> i64 {
    if value.is_null() {
        return 0;
    }
    match &unsafe { &*value }.payload {
        ObjectPayload::String(bytes) => bytes.len() as i64,
        _ => 0,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_string_code_point_at(value: *mut CandleObject, index: i64) -> u32 {
    if value.is_null() || index < 0 {
        set_typed_exception(TYPE_RANGE_ERROR, "String index out of range");
        return 0xFFFD;
    }
    match &unsafe { &*value }.payload {
        ObjectPayload::String(bytes) => {
            match bytes.offset(index as usize).filter(|&offset| offset < bytes.len()) {
                Some(byte_pos) => decode_utf8_scalar(bytes, byte_pos),
                None => {
                    set_typed_exception(TYPE_RANGE_ERROR, "String index out of range");
                    0xFFFD
                }
            }
        }
        _ => {
            set_string_exception("value is not a String");
            0xFFFD
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_string_substring(
    value: *mut CandleObject,
    start: i64,
    end: i64,
) -> *mut CandleObject {
    if value.is_null() || start < 0 || end < start {
        set_typed_exception(TYPE_RANGE_ERROR, "String range out of range");
        return ptr::null_mut();
    }
    let text = match &unsafe { &*value }.payload {
        ObjectPayload::String(bytes) => bytes,
        _ => {
            set_string_exception("value is not a String");
            return ptr::null_mut();
        }
    };
    let range = text.offset(start as usize).zip(text.offset(end as usize));
    let Some((from, to)) = range else {
        set_typed_exception(TYPE_RANGE_ERROR, "String range out of range");
        return ptr::null_mut();
    };
    heap_string(String::from_utf8_lossy(&text[from..to]).into_owned())
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_string_contains(
    value: *mut CandleObject,
    needle: *mut CandleObject,
) -> bool {
    if value.is_null() || needle.is_null() {
        return false;
    }
    let haystack = match &unsafe { &*value }.payload {
        ObjectPayload::String(bytes) => bytes,
        _ => return false,
    };
    let needle = match &unsafe { &*needle }.payload {
        ObjectPayload::String(bytes) => bytes,
        _ => return false,
    };
    needle.is_empty() || haystack.windows(needle.len()).any(|window| window == &needle[..])
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_rt_string_concat(
    left: *mut CandleObject,
    right: *mut CandleObject,
) -> *mut CandleObject {
    if left.is_null() || right.is_null() {
        return ptr::null_mut();
    }
    let mut heap = heap().lock().expect("Candle heap lock poisoned");
    if !heap.object_set.contains(&(left as usize)) || !heap.object_set.contains(&(right as usize)) {
        return ptr::null_mut();
    }
    // SAFETY: both pointers belong to the locked managed heap.
    let ObjectPayload::String(left) = &unsafe { &*left }.payload else {
        return ptr::null_mut();
    };
    let ObjectPayload::String(right) = &unsafe { &*right }.payload else {
        return ptr::null_mut();
    };
    let bytes = ManagedString::concat(left, right);
    heap.allocate(ObjectPayload::String(bytes), TYPE_STRING)
}

fn set_typed_exception(type_id: u32, message: &str) {
    let mut heap = heap().lock().expect("heap poisoned");
    let message = heap.allocate(
        ObjectPayload::String(message.as_bytes().into()),
        TYPE_STRING,
    );
    // The message has no root until we publish its owner. Finish the pair
    // under the same lock, without an intervening stress collection.
    let fields = InstanceFields::from([FieldWord::new(message as usize as u64)]);
    let object = heap.allocate_in_batch(
        ObjectPayload::Instance {
            fields,
            reference_mask: 1,
        },
        type_id,
    );
    drop(heap);
    candle_rt_exception_set(object);
}
fn set_string_exception(message: &str) {
    set_typed_exception(TYPE_STATE_ERROR, message);
}

fn unbox_bits(value: *mut CandleObject, expected_type: u32) -> u64 {
    if value.is_null() {
        set_typed_exception(TYPE_TYPE_ASSERTION_ERROR, "type assertion failed");
        return 0;
    }
    let object = unsafe { &*value };
    if object.type_id != expected_type {
        set_typed_exception(TYPE_TYPE_ASSERTION_ERROR, "type assertion failed");
        return 0;
    }
    match object.payload {
        ObjectPayload::Boxed { bits } => bits,
        _ => {
            set_string_exception("value is not boxed");
            0
        }
    }
}
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_unbox_int(value: *mut CandleObject) -> i64 {
    unbox_bits(value, TYPE_INT) as i64
}
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_unbox_double(value: *mut CandleObject) -> f64 {
    f64::from_bits(unbox_bits(value, TYPE_DOUBLE))
}
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_unbox_bool(value: *mut CandleObject) -> bool {
    unbox_bits(value, TYPE_BOOL) != 0
}
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_unbox_char(value: *mut CandleObject) -> u32 {
    unbox_bits(value, TYPE_CHAR) as u32
}
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_null_assert(value: *mut CandleObject) -> *mut CandleObject {
    if value.is_null() {
        set_typed_exception(TYPE_NULL_ASSERTION_ERROR, "null assertion failed");
        return ptr::null_mut();
    }
    value
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_assert_ref(
    value: *mut CandleObject,
    expected_type: u32,
) -> *mut CandleObject {
    // `value assert T` accepts any subtype of `T` — walk the superclass chain
    // in the type registry, the same way `catch` matching does
    // (`candle_rt_exception_matches`). Comparing the exact type id made even
    // the up-cast `Widget w = button assert Widget;` fail with
    // TypeAssertionError, which made `Object`-typed containers (KeepStore)
    // unusable for classes that participate in an inheritance hierarchy.
    let matches = if value.is_null() {
        false
    } else {
        let mut actual = candle_rt_object_type(value);
        let registry = type_registry();
        let guard = registry.lock().expect("Candle type registry lock poisoned");
        loop {
            if actual == expected_type {
                break true;
            }
            let Some((parent, _)) = guard.get(&actual) else {
                break false;
            };
            if *parent == 0 || *parent == actual {
                break false;
            }
            actual = *parent;
        }
    };
    if !matches {
        set_typed_exception(TYPE_TYPE_ASSERTION_ERROR, "type assertion failed");
        return ptr::null_mut();
    }
    value
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_box_int(value: i64) -> *mut CandleObject {
    heap()
        .lock()
        .expect("Candle heap lock poisoned")
        .allocate(ObjectPayload::Boxed { bits: value as u64 }, TYPE_INT)
}
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_box_double(value: f64) -> *mut CandleObject {
    heap().lock().expect("Candle heap lock poisoned").allocate(
        ObjectPayload::Boxed {
            bits: value.to_bits(),
        },
        TYPE_DOUBLE,
    )
}
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_box_bool(value: bool) -> *mut CandleObject {
    heap()
        .lock()
        .expect("Candle heap lock poisoned")
        .allocate(ObjectPayload::Boxed { bits: value as u64 }, TYPE_BOOL)
}
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_box_char(value: u32) -> *mut CandleObject {
    heap()
        .lock()
        .expect("Candle heap lock poisoned")
        .allocate(ObjectPayload::Boxed { bits: value as u64 }, TYPE_CHAR)
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_char_to_string(value: u32) -> *mut CandleObject {
    let ch = char::from_u32(value).unwrap_or('\u{FFFD}');
    let mut buf = [0u8; 4];
    let s = ch.encode_utf8(&mut buf);
    heap()
        .lock()
        .expect("Candle heap lock poisoned")
        .allocate(ObjectPayload::String(s.as_bytes().into()), TYPE_STRING)
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_list_new(
    type_id: u32,
    elements_are_references: bool,
) -> *mut CandleObject {
    heap().lock().expect("Candle heap lock poisoned").allocate(
        ObjectPayload::List {
            elements: Vec::new().into(),
            elements_are_references,
        },
        type_id,
    )
}
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_list_length(value: *mut CandleObject) -> i64 {
    if value.is_null() {
        return 0;
    }
    match &unsafe { &*value }.payload {
        ObjectPayload::List { elements, .. } => elements.len() as i64,
        _ => 0,
    }
}

// Ephemeral element pointers for native LLVM. Obtain them after the index
// check, never across a call that might resize the list. Keep the read and
// write paths separate. Only resizing requires exclusive access to the
// entire list. Writes require exclusive access to the addressed element.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_rt_list_data(value: *const CandleObject) -> *const u64 {
    match unsafe { value.as_ref() }.map(|object| &object.payload) {
        Some(ObjectPayload::List { elements, .. }) => elements.as_ptr(),
        _ => ptr::null(),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_rt_list_data_mut(value: *mut CandleObject) -> *mut u64 {
    match unsafe { value.as_ref() }.map(|object| &object.payload) {
        Some(ObjectPayload::List { elements, .. }) => elements.base,
        _ => ptr::null_mut(),
    }
}
// Large list buffers live outside the managed object headers. Charge only
// capacity growth, without locking the heap or running GC during a push.
static LIST_GROWTH: AtomicUsize = AtomicUsize::new(0);
const LIST_GC_THRESHOLD: usize = 128 * 1024 * 1024;

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_list_add(value: *mut CandleObject, element: u64) {
    if value.is_null() {
        return;
    }
    if let ObjectPayload::List { elements, .. } = &mut unsafe { &mut *value }.payload {
        let old = elements.capacity();
        elements.push(element);
        let capacity = elements.capacity();
        if capacity != old && capacity >= 512 {
            let charged = if old < 512 { capacity } else { capacity - old };
            LIST_GROWTH.fetch_add(charged * std::mem::size_of::<u64>(), Ordering::Relaxed);
        }
    }
}
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_list_get(value: *mut CandleObject, index: i64) -> u64 {
    if value.is_null() || index < 0 {
        set_typed_exception(TYPE_RANGE_ERROR, "List index out of range");
        return 0;
    }
    match &unsafe { &*value }.payload {
        ObjectPayload::List { elements, .. } => match elements.get(index as usize) {
            Some(value) => *value,
            None => {
                set_typed_exception(TYPE_RANGE_ERROR, "List index out of range");
                0
            }
        },
        _ => {
            set_string_exception("value is not a List");
            0
        }
    }
}
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_list_set(value: *mut CandleObject, index: i64, element: u64) -> bool {
    if value.is_null() || index < 0 {
        return false;
    }
    match &unsafe { &*value }.payload {
        ObjectPayload::List { elements, .. } if (index as usize) < elements.len() => {
            // SAFETY: the caller owns this slot and the list is not resized.
            unsafe { elements.base.add(index as usize).write(element) };
            true
        }
        _ => false,
    }
}
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_list_remove(value: *mut CandleObject, element: u64) -> bool {
    if value.is_null() {
        return false;
    }
    match &mut unsafe { &mut *value }.payload {
        ObjectPayload::List { elements, elements_are_references } => {
            if let Some(index) = collection_position(elements.iter().copied(), element, *elements_are_references) {
                elements.remove(index);
                true
            } else {
                false
            }
        }
        _ => false,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_list_contains(value: *mut CandleObject, element: u64) -> bool {
    if value.is_null() {
        return false;
    }
    match &unsafe { &*value }.payload {
        ObjectPayload::List { elements, elements_are_references } =>
            collection_position(elements.iter().copied(), element, *elements_are_references).is_some(),
        _ => false,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_map_new(
    type_id: u32,
    keys_are_references: bool,
    values_are_references: bool,
) -> *mut CandleObject {
    heap().lock().expect("Candle heap lock poisoned").allocate(
        ObjectPayload::Map {
            entries: Vec::new(),
            keys_are_references,
            values_are_references,
        },
        type_id,
    )
}
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_map_length(map: *mut CandleObject) -> i64 {
    if map.is_null() {
        return 0;
    }
    match &unsafe { &*map }.payload {
        ObjectPayload::Map { entries, .. } => entries.len() as i64,
        _ => 0,
    }
}
// Check membership once per lookup before interpreting a word as a pointer.
// Native callers and older modules can supply unboxed words in a reference list.
fn collection_position(
    mut words: impl Iterator<Item = u64>,
    needle: u64,
    references: bool,
) -> Option<usize> {
    if !references || needle == 0 {
        return words.position(|word| word == needle);
    }
    let heap = heap().lock().expect("Candle heap lock poisoned");
    if !heap.object_set.contains(&(needle as usize)) {
        return words.position(|word| word == needle);
    }
    // SAFETY: the heap lock keeps both checked objects alive during comparison.
    let target = unsafe { &(*(needle as *const CandleObject)).payload };
    words.position(|word| {
        if word == needle {
            return true;
        }
        if !heap.object_set.contains(&(word as usize)) {
            return false;
        }
        let other = unsafe { &(*(word as *const CandleObject)).payload };
        match (target, other) {
            (ObjectPayload::String(a), ObjectPayload::String(b)) => a == b,
            (ObjectPayload::Boxed { bits: a }, ObjectPayload::Boxed { bits: b }) => a == b,
            _ => false,
        }
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_map_set(map: *mut CandleObject, key: u64, value: u64) {
    if map.is_null() {
        return;
    }
    if let ObjectPayload::Map {
        entries,
        keys_are_references,
        ..
    } = &mut unsafe { &mut *map }.payload
    {
        if let Some(index) = collection_position(entries.iter().map(|entry| entry.0), key, *keys_are_references)
        {
            entries[index].1 = value;
        } else {
            entries.push((key, value));
        }
    }
}
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_map_get(map: *mut CandleObject, key: u64) -> u64 {
    if map.is_null() {
        set_typed_exception(TYPE_KEY_ERROR, "Map key not found");
        return 0;
    }
    match &unsafe { &*map }.payload {
        ObjectPayload::Map {
            entries,
            keys_are_references,
            ..
        } => match collection_position(entries.iter().map(|entry| entry.0), key, *keys_are_references)
        {
            Some(index) => entries[index].1,
            None => {
                set_typed_exception(TYPE_KEY_ERROR, "Map key not found");
                0
            }
        },
        _ => {
            set_string_exception("value is not a Map");
            0
        }
    }
}
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_map_contains_key(map: *mut CandleObject, key: u64) -> bool {
    if map.is_null() {
        return false;
    }
    match &unsafe { &*map }.payload {
        ObjectPayload::Map {
            entries,
            keys_are_references,
            ..
        } => collection_position(entries.iter().map(|entry| entry.0), key, *keys_are_references).is_some(),
        _ => false,
    }
}
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_map_remove(map: *mut CandleObject, key: u64) -> bool {
    if map.is_null() {
        return false;
    }
    match &mut unsafe { &mut *map }.payload {
        ObjectPayload::Map {
            entries,
            keys_are_references,
            ..
        } => {
            if let Some(index) = collection_position(entries.iter().map(|entry| entry.0), key, *keys_are_references)
            {
                entries.remove(index);
                true
            } else {
                false
            }
        }
        _ => false,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_set_new(
    type_id: u32,
    elements_are_references: bool,
) -> *mut CandleObject {
    heap().lock().expect("Candle heap lock poisoned").allocate(
        ObjectPayload::Set {
            elements: Vec::new(),
            elements_are_references,
        },
        type_id,
    )
}
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_set_length(value: *mut CandleObject) -> i64 {
    if value.is_null() {
        return 0;
    }
    match &unsafe { &*value }.payload {
        ObjectPayload::Set { elements, .. } => elements.len() as i64,
        _ => 0,
    }
}
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_set_add(value: *mut CandleObject, element: u64) -> bool {
    if value.is_null() {
        return false;
    }
    match &mut unsafe { &mut *value }.payload {
        ObjectPayload::Set { elements, elements_are_references } => {
            if collection_position(elements.iter().copied(), element, *elements_are_references).is_some() {
                false
            } else {
                elements.push(element);
                true
            }
        }
        _ => false,
    }
}
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_set_contains(value: *mut CandleObject, element: u64) -> bool {
    if value.is_null() {
        return false;
    }
    match &unsafe { &*value }.payload {
        ObjectPayload::Set { elements, elements_are_references } =>
            collection_position(elements.iter().copied(), element, *elements_are_references).is_some(),
        _ => false,
    }
}
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_set_remove(value: *mut CandleObject, element: u64) -> bool {
    if value.is_null() {
        return false;
    }
    match &mut unsafe { &mut *value }.payload {
        ObjectPayload::Set { elements, elements_are_references } => {
            if let Some(index) = collection_position(elements.iter().copied(), element, *elements_are_references) {
                elements.remove(index);
                true
            } else {
                false
            }
        }
        _ => false,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_set_to_list(type_id: u32, set: *mut CandleObject) -> *mut CandleObject {
    if set.is_null() {
        return ptr::null_mut();
    }
    let (elements, references) = match &unsafe { &*set }.payload {
        ObjectPayload::Set {
            elements,
            elements_are_references,
        } => (ListWords::from(elements.clone()), *elements_are_references),
        _ => return ptr::null_mut(),
    };
    heap().lock().expect("heap poisoned").allocate(
        ObjectPayload::List {
            elements,
            elements_are_references: references,
        },
        type_id,
    )
}
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_map_keys(type_id: u32, map: *mut CandleObject) -> *mut CandleObject {
    if map.is_null() {
        return ptr::null_mut();
    }
    let (elements, references) = match &unsafe { &*map }.payload {
        ObjectPayload::Map {
            entries,
            keys_are_references,
            ..
        } => (
            entries.iter().map(|entry| entry.0).collect(),
            *keys_are_references,
        ),
        _ => return ptr::null_mut(),
    };
    heap().lock().expect("heap poisoned").allocate(
        ObjectPayload::List {
            elements,
            elements_are_references: references,
        },
        type_id,
    )
}
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_map_values(type_id: u32, map: *mut CandleObject) -> *mut CandleObject {
    if map.is_null() {
        return ptr::null_mut();
    }
    let (elements, references) = match &unsafe { &*map }.payload {
        ObjectPayload::Map {
            entries,
            values_are_references,
            ..
        } => (
            entries.iter().map(|entry| entry.1).collect(),
            *values_are_references,
        ),
        _ => return ptr::null_mut(),
    };
    heap().lock().expect("heap poisoned").allocate(
        ObjectPayload::List {
            elements,
            elements_are_references: references,
        },
        type_id,
    )
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_string_starts_with(
    value: *mut CandleObject,
    prefix: *mut CandleObject,
) -> bool {
    if value.is_null() || prefix.is_null() { return false; }
    match (&unsafe { &*value }.payload, &unsafe { &*prefix }.payload) {
        (ObjectPayload::String(value), ObjectPayload::String(prefix)) => value.starts_with(prefix),
        _ => false,
    }
}
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_string_ends_with(
    value: *mut CandleObject,
    suffix: *mut CandleObject,
) -> bool {
    if value.is_null() || suffix.is_null() { return false; }
    match (&unsafe { &*value }.payload, &unsafe { &*suffix }.payload) {
        (ObjectPayload::String(value), ObjectPayload::String(suffix)) => value.ends_with(suffix),
        _ => false,
    }
}
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_string_iterator_new(
    type_id: u32,
    string: *mut CandleObject,
) -> *mut CandleObject {
    heap()
        .lock()
        .expect("heap poisoned")
        .allocate(
            ObjectPayload::StringIterator {
                string,
                current_offset: -1,
                next_offset: 0,
            },
            type_id,
        )
}

/// Byte length of the string payload behind `value`.
fn string_byte_length(value: *mut CandleObject) -> usize {
    if value.is_null() {
        return 0;
    }
    match &unsafe { &*value }.payload {
        ObjectPayload::String(bytes) => bytes.len(),
        _ => 0,
    }
}

/// Width of the UTF-8 sequence starting at `offset` in the string behind `value`.
fn string_sequence_width(value: *mut CandleObject, offset: usize) -> usize {
    match &unsafe { &*value }.payload {
        ObjectPayload::String(bytes) if offset < bytes.len() => {
            utf8_sequence_width(bytes[offset])
        }
        _ => 1,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_string_iterator_move_next(iterator: *mut CandleObject) -> bool {
    let ObjectPayload::StringIterator {
        string,
        current_offset,
        next_offset,
    } = &mut unsafe { &mut *iterator }.payload
    else {
        return false;
    };
    let byte_length = string_byte_length(*string);
    if *next_offset < 0 || *next_offset as usize >= byte_length {
        *current_offset = byte_length as i64;
        *next_offset = byte_length as i64;
        return false;
    }
    let offset = *next_offset as usize;
    *current_offset = *next_offset;
    *next_offset += string_sequence_width(*string, offset) as i64;
    true
}
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_string_iterator_current(iterator: *mut CandleObject) -> u64 {
    let ObjectPayload::StringIterator {
        string,
        current_offset,
        ..
    } = &unsafe { &*iterator }.payload
    else {
        return 0;
    };
    if *current_offset < 0 {
        return 0;
    }
    let offset = *current_offset as usize;
    match &unsafe { &**string }.payload {
        ObjectPayload::String(bytes) if offset < bytes.len() => {
            decode_utf8_scalar(bytes, offset) as u64
        }
        _ => 0,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_list_iterator_new(
    type_id: u32,
    list: *mut CandleObject,
) -> *mut CandleObject {
    heap()
        .lock()
        .expect("Candle heap lock poisoned")
        .allocate(ObjectPayload::ListIterator { list, index: -1 }, type_id)
}
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_list_iterator_move_next(iterator: *mut CandleObject) -> bool {
    if iterator.is_null() {
        return false;
    }
    let ObjectPayload::ListIterator { list, index } = &mut unsafe { &mut *iterator }.payload else {
        return false;
    };
    let length = candle_rt_list_length(*list);
    if *index + 1 < length {
        *index += 1;
        true
    } else {
        *index = length;
        false
    }
}
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_list_iterator_current(iterator: *mut CandleObject) -> u64 {
    if iterator.is_null() {
        return 0;
    }
    let ObjectPayload::ListIterator { list, index } = &unsafe { &*iterator }.payload else {
        return 0;
    };
    candle_rt_list_get(*list, *index)
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_future_new(type_id: u32) -> *mut CandleObject {
    heap().lock().expect("heap poisoned").allocate(
        ObjectPayload::Future(Box::new(FutureData {
            state: FutureState::Pending,
            value: 0,
            value_is_reference: false,
            error: ptr::null_mut(),
            continuations: Vec::new(),
            resume: None,
            suspend_state: 0,
            slots: Vec::new(),
            reference_mask: 0,
            awaiting: ptr::null_mut(),
        })),
        type_id,
    )
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_async_future_new(
    type_id: u32,
    resume: unsafe extern "C" fn(*mut CandleObject),
    slot_count: i64,
    reference_mask: u64,
) -> *mut CandleObject {
    heap().lock().expect("heap poisoned").allocate(
        ObjectPayload::Future(Box::new(FutureData {
            state: FutureState::Pending,
            value: 0,
            value_is_reference: false,
            error: ptr::null_mut(),
            continuations: Vec::new(),
            resume: Some(resume),
            suspend_state: 0,
            slots: vec![0; slot_count.max(0) as usize],
            reference_mask,
            awaiting: ptr::null_mut(),
        })),
        type_id,
    )
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_async_schedule(future: *mut CandleObject) -> bool {
    let resume = match unsafe { &*future }.payload.as_future() {
        Some(FutureData {
            resume: Some(resume),
            state: FutureState::Pending,
            ..
        }) => *resume,
        _ => return false,
    };
    scheduler()
        .lock()
        .expect("scheduler lock poisoned")
        .ready
        .push_back(Continuation {
            resume,
            context: future,
        });
    true
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_async_suspend(
    owner: *mut CandleObject,
    awaited: *mut CandleObject,
    state: i64,
) -> bool {
    let resume = match unsafe { &mut *owner }.payload.as_future_mut() {
        Some(FutureData {
            resume: Some(resume),
            suspend_state,
            awaiting,
            state: FutureState::Pending,
            ..
        }) => {
            *suspend_state = state;
            *awaiting = awaited;
            *resume
        }
        _ => return false,
    };
    #[cfg(feature = "devtools")]
    devtools::suspend(owner, awaited, state);
    candle_rt_future_then(awaited, resume, owner)
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_async_state(future: *mut CandleObject) -> i64 {
    match unsafe { &*future }.payload.as_future() {
        Some(FutureData { suspend_state, .. }) => *suspend_state,
        _ => -1,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_async_awaited(future: *mut CandleObject) -> *mut CandleObject {
    match unsafe { &*future }.payload.as_future() {
        Some(FutureData { awaiting, .. }) => *awaiting,
        _ => ptr::null_mut(),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_async_get_slot(future: *mut CandleObject, index: i64) -> u64 {
    match unsafe { &*future }.payload.as_future() {
        Some(FutureData { slots, .. }) => slots.get(index as usize).copied().unwrap_or(0),
        _ => 0,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_async_set_slot(future: *mut CandleObject, index: i64, value: u64) {
    if let Some(FutureData { slots, .. }) = unsafe { &mut *future }.payload.as_future_mut() {
        if let Some(slot) = slots.get_mut(index as usize) {
            *slot = value;
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_future_state(future: *mut CandleObject) -> i64 {
    if future.is_null() {
        return -1;
    }
    match unsafe { &*future }.payload.as_future() {
        Some(FutureData { state, .. }) => *state as i64,
        _ => -1,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_future_complete(
    future: *mut CandleObject,
    value: u64,
    value_is_reference: bool,
) -> bool {
    if future.is_null() {
        return false;
    }
    let continuations = match unsafe { &mut *future }.payload.as_future_mut() {
        Some(FutureData {
            state,
            value: slot,
            value_is_reference: slot_is_reference,
            continuations,
            resume,
            slots,
            reference_mask,
            awaiting,
            ..
        }) if *state == FutureState::Pending => {
            *state = FutureState::Completed;
            *slot = value;
            *slot_is_reference = value_is_reference;
            *resume = None;
            slots.fill(0);
            *reference_mask = 0;
            *awaiting = ptr::null_mut();
            std::mem::take(continuations)
        }
        _ => return false,
    };
    #[cfg(feature = "devtools")]
    devtools::future(future, "Complete", 0);
    scheduler()
        .lock()
        .expect("scheduler lock poisoned")
        .ready
        .extend(continuations);
    true
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_future_fail(
    future: *mut CandleObject,
    error: *mut CandleObject,
) -> bool {
    if future.is_null() {
        return false;
    }
    let continuations = match unsafe { &mut *future }.payload.as_future_mut() {
        Some(FutureData {
            state,
            error: slot,
            continuations,
            resume,
            slots,
            reference_mask,
            awaiting,
            ..
        }) if *state == FutureState::Pending => {
            *state = FutureState::Failed;
            *slot = error;
            *resume = None;
            slots.fill(0);
            *reference_mask = 0;
            *awaiting = ptr::null_mut();
            std::mem::take(continuations)
        }
        _ => return false,
    };
    #[cfg(feature = "devtools")]
    devtools::future(future, "Fail", 0);
    scheduler()
        .lock()
        .expect("scheduler lock poisoned")
        .ready
        .extend(continuations);
    true
}

