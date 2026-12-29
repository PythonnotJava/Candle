// Fetch supports UTF-8 text, packed bytes and consumer-driven ReadableStream pulls.
EM_JS(int, web_headers, (), {
    const api = Module['cwWeb'];
    return api.guard(() => api.store(new Headers()));
});

void *cweb_headers(void) { return web_main() ? web_wrap(web_headers()) : NULL; }

EM_JS(void, web_header_set, (int id, const char *k, int kn, const char *v, int vn), {
    const api = Module['cwWeb'];
    api.guard(() => api.get(id).set(api.text(k, kn), api.text(v, vn)));
});

void cweb_header_set(void *headers, void *key, void *value) {
    if (web_main()) web_header_set(web_id(headers), WEB_TEXT(key), WEB_TEXT(value));
}

static void *web_response(int id) {
    BrowserRef *ref = web_wrap(id);
    if (!ref) return NULL;
    cw_retain(ref);
    const int bytes = EM_ASM_INT({
        const api = Module['cwWeb'];
        const result = api.get($0);
        const body = result.body;
        result.body = null;
        return api.store(body);
    }, id);
    ref->body = web_adopt_bytes(bytes);
    cw_release(ref);
    return ref;
}

EMSCRIPTEN_KEEPALIVE void cweb_resolve_response(void *future, int response) {
    void *result = web_response(response);
    cw_retain(result);
    cw_future_resolve(future, result);
    cw_release(result);
}

EM_JS(int, web_fetch_js, (const char *m, int mn, const char *u, int un,
    const uint8_t *b, int bn, const char *c, int cn, int headers, int ms,
    void *destination, int callback, int binary, int stream), {
    const api = Module['cwWeb'];
    const method = api.text(m, mn).toUpperCase(), url = api.text(u, un);
    const contentType = api.text(c, cn), controller = new AbortController();
    let timer = 0, expired = false;
    const id = callback ? api.register(destination, () => {
        if (timer) clearTimeout(timer);
        controller.abort();
    }) : 0;
    async function request() {
        try {
            const outgoing = new Headers(headers ? api.get(headers) : undefined);
            if (contentType && !outgoing.has('Content-Type')) outgoing.set('Content-Type', contentType);
            const options = {method, headers:outgoing, signal:controller.signal};
            if (method !== 'GET' && method !== 'HEAD' && b)
                options.body = binary ? api.snapshot(b, bn) : api.text(b, bn);
            if (ms) timer = setTimeout(() => { expired = true; controller.abort(); }, ms);
            const response = await fetch(url, options);
            const result = {status:response.status, url:response.url, headers:new Headers(response.headers),
                            statusText:response.statusText, error:""};
            if (stream) {
                // No read is issued until Candle explicitly pulls the next chunk.
                result.reader = response.body ? response.body.getReader() : null;
                result.busy = false;
                result.cancel = () => {
                    const reader = result.reader;
                    if (!reader) return;
                    result.reader = null;
                    reader.cancel().catch(() => {}).finally(() => reader.releaseLock());
                    controller.abort();
                };
                result.disposeCandleResource = result.cancel;
            } else {
                const bytes = await response.arrayBuffer();
                if (bytes.byteLength > 536870912) throw new RangeError('Response exceeds 512 MiB. Use Fetch.open().');
                result.body = new Uint8Array(bytes);
            }
            return result;
        } catch (err) {
            const error = expired ? 'Fetch timeout' : String(err && err.message || err);
            return {status:0, url, statusText:"", body:new Uint8Array(), headers:null, error};
        } finally {
            if (timer) clearTimeout(timer);
        }
    }
    request().then(result => {
        if (!callback) {
            _cweb_resolve_response(destination, api.store(result));
        } else if (api.active(id)) {
            try { _cweb_dispatch(destination, 3, api.store(result), 0); }
            finally { api.cancel(id); }
        }
    });
    return id;
});

void *cweb_fetch(void *method, void *url, void *body, void *content_type,
                 void *headers, int64_t timeout_ms) {
    if (!web_main()) return NULL;
    int ms = web_timeout(timeout_ms);
    if (ms < 0) return NULL;
    void *future = cw_future_new();
    web_fetch_js(WEB_TEXT(method), WEB_TEXT(url), (const uint8_t *)WEB_TEXT(body), WEB_TEXT(content_type),
                 web_id(headers), ms, future, 0, 0, 0);
    return future;
}

int64_t cweb_fetch_callback(void *method, void *url, void *body, void *content_type,
                            void *headers, int64_t timeout_ms, void *handler) {
    if (!web_main()) return 0;
    int ms = web_timeout(timeout_ms);
    if (ms < 0) return 0;
    int id = web_fetch_js(WEB_TEXT(method), WEB_TEXT(url), (const uint8_t *)WEB_TEXT(body), WEB_TEXT(content_type),
                          web_id(headers), ms, handler, 1, 0, 0);
    return web_registration(id, handler);
}

void *cweb_binary_fetch(void *method, void *url, void *storage, int64_t offset, int64_t length,
                        void *content_type, void *headers, int64_t timeout_ms, bool stream) {
    if (!web_main()) return NULL;
    int ms = web_timeout(timeout_ms);
    if (ms < 0) return NULL;
    uint8_t *data = storage ? web_input(storage, offset, length) : NULL;
    if (storage && !data) return NULL;
    void *future = cw_future_new();
    web_fetch_js(WEB_TEXT(method), WEB_TEXT(url), data, (int)length, WEB_TEXT(content_type),
                 web_id(headers), ms, future, 0, 1, stream);
    return future;
}

EM_JS(void, web_stream_read, (void *future, void *owner, int id, int ms), {
    const api = Module['cwWeb'];
    async function read() {
        const state = api.get(id);
        if (state.busy) throw new Error("Only one Fetch read may be pending");
        const reader = state.reader;
        if (!reader) return null;
        state.busy = true;
        let expired = false;
        const timer = ms ? setTimeout(() => { expired = true; state.cancel(); }, ms) : 0;
        try {
            const chunk = await reader.read();
            if (expired) throw new Error('Fetch read timeout');
            if (!state.reader) return null;
            if (!chunk.done) return chunk.value;
            state.reader = null;
            reader.releaseLock();
            return null;
        } catch (err) {
            if (!state.reader && !expired) return null;
            state.cancel();
            throw err;
        } finally {
            if (timer) clearTimeout(timer);
            state.busy = false;
        }
    }
    api.completeBytes(future, owner, read());
});

void *cweb_stream_read(void *response, int64_t timeout_ms) {
    if (!web_main()) return NULL;
    int ms = web_timeout(timeout_ms);
    if (ms < 0) return NULL;
    void *future = cw_future_new();
    cw_retain(response);
    web_stream_read(future, response, web_id(response), ms);
    return future;
}

void cweb_stream_cancel(void *response) {
    if (!web_main()) return;
    EM_ASM({
        const api = Module['cwWeb'];
        api.guard(() => api.get($0).cancel());
    }, web_id(response));
}

EM_JS(int, web_response_status, (int id), {
    const api = Module['cwWeb'];
    return api.guard(() => api.get(id).status);
});

int64_t cweb_response_status(void *response) {
    return web_main() ? web_response_status(web_id(response)) : 0;
}

EM_JS(BrowserString *, web_response_text, (int id, int field, const char *p, int n), {
    const api = Module['cwWeb'];
    return api.guard(() => {
        const response = api.get(id);
        switch (field) {
            case 1: return api.string(response.url);
            case 2: return api.string(response.statusText);
            case 3: return api.string(response.error);
            case 4: return api.string(response.headers && response.headers.get(api.text(p, n)) || "");
            default: throw new Error('Unknown Fetch response field');
        }
    });
});

static BrowserRef *web_buffered(void *response) {
    BrowserRef *ref = response;
    if (web_id(response) <= 0 || !ref->body) {
        cw_error("StateError", "Response has no buffered body");
        return NULL;
    }
    return ref;
}

void *cweb_response_bytes(void *response) {
    if (!web_main()) return NULL;
    BrowserRef *ref = web_buffered(response);
    if (!ref) return NULL;
    const int64_t n = td_length(ref->body);
    void *copy = td_alloc(n);
    if (n) memcpy(td_bytes(copy, 0, n), td_bytes(ref->body, 0, n), (size_t)n);
    return copy;
}

void *cweb_response_text(void *response, int64_t field, void *key) {
    if (!web_main()) return NULL;
    if (field == 0) {
        BrowserRef *ref = web_buffered(response);
        if (!ref) return NULL;
        if (!ref->text) {
            int64_t n = td_length(ref->body);
            const uint8_t *bytes = td_bytes(ref->body, 0, n);
            // Browser Response.text strips an initial BOM and replaces invalid UTF-8.
            int skip = n >= 3 && bytes[0] == 0xef && bytes[1] == 0xbb && bytes[2] == 0xbf ? 3 : 0;
            ref->text = candle_rt_string_from_utf8((const char *)bytes + skip, n - skip);
        }
        return ref->text;
    }
    return web_text(web_response_text(web_id(response), (int)field, WEB_TEXT(key)));
}
