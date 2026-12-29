// The JS buffer is transient. Consume it once and use packed typed_data storage
// for all subsequent operations, including transfers to parallel sections.
static void *web_adopt_bytes(int id) {
    if (id <= 0) return NULL;
    int n = EM_ASM_INT({ return Module['cwWeb'].get($0).byteLength; }, id);
    if (n < 0 || n > 536870912) {
        EM_ASM({ Module['cwWeb'].drop($0); }, id);
        cw_error("RangeError", "Browser byte buffer exceeds 512 MiB");
        return NULL;
    }
    WebTypedBuffer *value = td_alloc(n);
    uint8_t *out = td_bytes(value, 0, n);
    EM_ASM({
        const api = Module['cwWeb'];
        HEAPU8.set(api.get($0), $1);
        api.drop($0);
    }, id, out);
    return value;
}

// Negative payload indicates a rejected promise. Zero means end of input.
EMSCRIPTEN_KEEPALIVE void cweb_settle_bytes(void *future, void *owner, int payload, BrowserString *error) {
    if (payload < 0) {
        cweb_browser_error(error);
        cw_future_reject(future, candle_rt_exception_take());
    } else {
        void *result = web_adopt_bytes(payload);
        if (candle_rt_exception_has()) cw_future_reject(future, candle_rt_exception_take());
        else cw_future_resolve(future, result);
    }
    cw_release(owner);
}

static uint8_t *web_input(void *storage, int64_t offset, int64_t length) {
    uint8_t *data = td_bytes(storage, offset, length);
    if (!data) cw_error("RangeError", "Invalid browser byte view");
    return data;
}
