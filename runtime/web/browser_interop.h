// A JS capability must be registered explicitly by the embedding page. Copy
// inputs before the first microtask and keep the destination rooted until settled.
EMSCRIPTEN_KEEPALIVE void cweb_settle_call(void *future, BrowserString *result, int failed) {
    if (failed) {
        cw_error("StateError", result ? result->text : "JavaScript call failed");
        free(result);
        cw_future_reject(future, candle_rt_exception_take());
    } else {
        cw_future_resolve(future, web_text(result));
    }
}

EM_JS(void, web_invoke_js, (void *destination, const char *n, int nn, const char *p, int pn), {
    const api = Module['cwWeb'];
    const name = api.text(n, nn), input = api.text(p, pn);
    Promise.resolve().then(() => window['Candle']['invoke'](name, input)).then(value => {
        if (typeof value !== 'string') throw new TypeError('Candle host function must return a string');
        return api.string(value);
    }).then(result => _cweb_settle_call(destination, result, 0), error => {
        let message = 0;
        try { message = api.string(String(error && error.message || error)); } catch (_) {}
        _cweb_settle_call(destination, message, 1);
    });
});

void *cweb_invoke(void *name, void *input) {
    if (!web_main()) return NULL;
    void *future = cw_future_new();
    web_invoke_js(future, WEB_TEXT(name), WEB_TEXT(input));
    return future;
}
