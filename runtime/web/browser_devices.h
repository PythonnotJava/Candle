// Capability policies live in lib/web. Keep JS objects in the page realm and
// pin managed handles for the full lifetime of asynchronous device operations.
EM_JS(int, web_has_feature, (const char *p, int n), {
    return Module['cwDevices'].has(Module['cwWeb'].text(p,n));
});
bool cweb_supports(void *feature) {
    return web_main() && web_has_feature(WEB_TEXT(feature));
}

EMSCRIPTEN_KEEPALIVE void cweb_settle_resource(void *future, int id, BrowserString *error) {
    if (id <= 0) {
        cweb_browser_error(error);
        cw_future_reject(future, candle_rt_exception_take());
    } else cw_future_resolve(future, web_wrap(id));
}

EM_JS(void, web_request_resource, (void *future, const char *k, int kn, const char *p, int pn), {
    const api = Module['cwWeb'];
    Module['cwDevices'].request(api.text(k,kn), api.text(p,pn)).then(resource => {
        _cweb_settle_resource(future,api.store(resource),0);
    }, error => _cweb_settle_resource(future,0,Module['cwDevices'].failure(error)));
});
void *cweb_request(void *kind, void *option) {
    if (!web_main()) return NULL;
    void *future = cw_future_new();
    if (future) web_request_resource(future, WEB_TEXT(kind), WEB_TEXT(option));
    return future;
}

EM_JS(void, web_device_action, (void *future, void *owner, int id, int target,
    const char *k, int kn, const char *p, int pn, const uint8_t *b, int bn, int index), {
    const api = Module['cwWeb'];
    const service = Module['cwDevices'];
    service.act(id, target, api.text(k,kn), api.text(p,pn), b, bn, index)
        .then(value => api.string(value))
        .then(result => _cweb_settle_call(future,result,0),
              error => _cweb_settle_call(future,service.failure(error),1))
        .finally(() => _cweb_release_callback(owner));
});

void *cweb_action(void *owner, void *target, void *op, void *text,
                  void *storage, int64_t offset, int64_t n, int64_t index) {
    if (!web_main()) return NULL;
    const uint8_t *bytes = storage ? web_input(storage, offset, n) : NULL;
    if (storage && !bytes) return NULL;
    void *future = cw_future_new();
    if (future) {
        cw_retain(owner);
        web_device_action(future, owner, web_id(owner), web_id(target), WEB_TEXT(op),
            WEB_TEXT(text), bytes, storage ? (int)n : 0, index < 0 || index > INT32_MAX ? -1 : (int)index);
    }
    return future;
}

EM_JS(void, web_device_read, (void *future, void *owner, int id, int index, int length), {
    Module['cwWeb'].completeBytes(future,owner,Module['cwDevices'].read(id,index,length));
});
void *cweb_device_read(void *owner, int64_t index, int64_t size) {
    if (!web_main()) return NULL;
    if (index < 0 || index > INT32_MAX || size < 0 || size > 536870912) {
        cw_error("RangeError", "Invalid browser read range");
        return NULL;
    }
    void *future = cw_future_new();
    if (future) {
        cw_retain(owner);
        web_device_read(future,owner,web_id(owner),(int)index,(int)size);
    }
    return future;
}

EM_JS(BrowserString *, web_device_name, (int id), {
    const api = Module['cwWeb'];
    return api.guard(() => api.string(api.get(id).label));
});
void *cweb_device_name(void *owner) {
    return web_main() ? web_text(web_device_name(web_id(owner))) : NULL;
}
