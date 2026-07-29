fn http_failure(message: impl AsRef<str>) -> *mut CandleObject {
    set_typed_exception(TYPE_HTTP_EXCEPTION, message.as_ref());
    ptr::null_mut()
}

