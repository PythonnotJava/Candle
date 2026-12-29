// The legacy string form creates a fresh instance per call and only accepts
// explicitly exported integer functions. Typed jobs use the bridge below.
struct Frame;
extern bool candle_rt_future_complete(struct Frame *frame, int64_t value, bool reference);

EMSCRIPTEN_KEEPALIVE void cweb_settle_compute(void *future, int64_t value, int failed,
                                            BrowserString *error) {
    if (failed) {
        cw_error("StateError", error ? error->text : "Worker computation failed");
        free(error);
        cw_future_reject(future, candle_rt_exception_take());
    } else if (candle_rt_future_complete(future, value, false)) {
        // cw_future_resolve is for references. This host result is an unboxed
        // signed i64, which must never be followed as a GC pointer.
        cw_release(future);
    }
}

EM_JS(void, web_compute_start, (void *future, const char *fn, int fn_len, int64_t *args,
                               int argc, int timeout_ms), {
    const api = Module['cwWeb'];
    const jobs = Module['cwComputeJobs'] || (Module['cwComputeJobs'] = new Map());
    let worker, timer;
    function finish(value, error) {
        // Comparing the callback also protects against a stale event after
        // the old Future address has been recycled for another request.
        if (jobs.get(future) !== cancel) return;
        jobs.delete(future);
        if (timer) clearTimeout(timer);
        if (worker) worker.terminate();
        if (error != null) {
            let message = 0;
            try { message = api.string(String(error)); } catch (_) {}
            _cweb_settle_compute(future, BigInt(0), 1, message);
        } else {
            _cweb_settle_compute(future, value, 0, 0);
        }
    }
    function cancel() { finish(null, "Web.compute cancelled"); }
    jobs.set(future, cancel);
    try {
        const name = api.text(fn, fn_len);
        const names = Module['candleExports'];
        const arities = Module['candleIntArity'];
        if (!Array.isArray(names) || !names.includes(name))
            throw new Error("Web.compute requires --export " + name);
        if (!arities || !Object.prototype.hasOwnProperty.call(arities, name))
            throw new Error("Web.compute requires int parameters and an int return value");
        if (argc !== arities[name])
            throw new Error("Web.compute expected " + arities[name] + " arguments for " + name);
        if (timeout_ms < 0) throw new Error("Invalid Web.compute timeout");
        const script = Module['candleScriptURL'];
        const threads = Module['candleThreads'] || 1;
        // Copy the argument words before yielding. The typed view may be
        // backed by SharedArrayBuffer, or become invalid on Wasm heap growth.
        const values = new BigInt64Array(HEAPU8.buffer, args, argc).slice();
        worker = new Worker(new URL("compute.js", script), {name: "candle-compute"});
        worker.onmessage = event => {
            const result = event.data;
            if (result && typeof result.value === "bigint") finish(result.value, null);
            else finish(null, result && result.error || "Invalid Web.compute result");
        };
        worker.onerror = event => {
            event.preventDefault();
            finish(null, event.message || "Unable to start the compute worker");
        };
        worker.onmessageerror = () => finish(null, "Invalid Web.compute message");
        if (timeout_ms) timer = setTimeout(() => finish(null, "Web.compute timeout"), timeout_ms);
        worker.postMessage({script, threads, name, args:values}, [values.buffer]);
    } catch (error) {
        finish(null, error && error.message || String(error));
    }
});

void *cweb_compute(void *name, void *arguments, int64_t timeout_ms) {
    if (!web_main()) return NULL;
    void *future = cw_future_new();
    if (!future) return NULL;
    int ms = timeout_ms < 0 || timeout_ms > INT32_MAX ? -1 : (int)timeout_ms;
    web_compute_start(future, WEB_TEXT(name), cw_list_data(arguments),
                      (int)candle_rt_list_length(arguments), ms);
    return future;
}

EM_JS(int, web_compute_stop, (void *future), {
    const jobs = Module['cwComputeJobs'];
    const cancel = jobs && jobs.get(future);
    if (!cancel) return 0;
    cancel();
    return 1;
});

bool cweb_compute_cancel(void *future) {
    return web_main() && web_compute_stop(future);
}

// The schema and scheduler belong to lib/web. This bridge only transfers
// snapshots and manages the lifetime of the outstanding Future and callback.
EM_JS(void, web_submit_packet, (void *future, const char *fn, int len, const uint8_t *data,
                               int size, int timeout, int priority, void *progress), {
    const api = Module['cwWeb'];
    let promise;
    try {
        promise = Module['cwPool'].submit(future, api.text(fn,len), api.snapshot(data,size),
            timeout, priority, value => _cweb_dispatch(progress, 2, 0, value));
    } catch (error) { promise = Promise.reject(error); }
    api.completeBytes(future, progress, promise);
});

void *cweb_submit(void *name, void *storage, int64_t offset, int64_t length, int64_t timeout,
                  int64_t priority, void *progress) {
    if (!web_main()) return NULL;
    uint8_t *bytes = web_input(storage, offset, length);
    if (!bytes) return NULL;
    void *future = cw_future_new();
    if (!future) return NULL;
    cw_retain(progress);
    web_submit_packet(future, WEB_TEXT(name), bytes, (int)length,
        timeout < 0 || timeout > INT32_MAX ? -1 : (int)timeout,
        priority > INT32_MAX ? INT32_MAX : priority < INT32_MIN ? INT32_MIN : (int)priority, progress);
    return future;
}

void cweb_link_job(void *decoded, void *transfer) {
    if (!web_main()) return;
    EM_ASM({
        const jobs = Module['cwComputeJobs'];
        const cancel = jobs && jobs.get($1);
        if (cancel) {
            cancel.outer = $0;
            jobs.set($0, cancel);
        }
    }, decoded, transfer);
}

void cweb_pool_size(int64_t count) {
    if (!web_main()) return;
    if (count < 0 || count > 32) {
        cw_error("RangeError", "Web.setComputeWorkers expects 0 to 32");
        return;
    }
    EM_ASM({ if (Module['cwPool']) Module['cwPool'].resize($0); }, (int)count);
}

void *cweb_worker_input(void) {
    if (!web_main()) return NULL;
    int id = EM_ASM_INT({
        const data = Module['cwInput'];
        Module['cwInput'] = null;
        return Module['cwWeb'].store(data);
    });
    if (!id) cw_error("StateError", "Missing Web.compute input");
    return web_adopt_bytes(id);
}

void cweb_publish(void *storage, int64_t offset, int64_t length) {
    if (!web_main()) return;
    const uint8_t *bytes = web_input(storage, offset, length);
    if (bytes) EM_ASM({ Module['cwResult'] = HEAPU8.slice($0, $0 + $1); }, bytes, (int)length);
}

void cweb_progress(double fraction) {
    if (!web_main()) return;
    if (!(fraction >= 0.0 && fraction <= 1.0)) {
        cw_error("RangeError", "Web.reportProgress expects a value from 0 to 1");
        return;
    }
    int sent = EM_ASM_INT({
        if (!Module['cwProgress']) return 0;
        Module['cwProgress']($0);
        return 1;
    }, fraction);
    if (!sent) cw_error("StateError", "Web.reportProgress requires a typed compute Worker");
}
