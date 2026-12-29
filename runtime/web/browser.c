// Browser-only ABI used by lib/web. All JavaScript objects stay in the main realm.
// Wasm retains only managed wrappers, plus callback roots owned by live registrations.
#include "core.h"
#include "async.h"
#include <emscripten.h>
#include <emscripten/threading.h>
#include <limits.h>
#include <stdlib.h>
#include <string.h>

// Transfer UTF-8 with explicit lengths in both directions, including embedded NUL.
#define WEB_TEXT(value) cw_utf8(value), (int)candle_rt_string_byte_length(value)
typedef struct { uint32_t length; char text[]; } BrowserString;
typedef struct { uint32_t magic; int id; void *body, *text; } BrowserRef;
typedef struct WebTypedBuffer WebTypedBuffer;
WebTypedBuffer *td_alloc(int64_t size);
int64_t td_length(WebTypedBuffer *buffer);
uint8_t *td_bytes(WebTypedBuffer *buffer, int64_t offset, int64_t length);
#define BROWSER_REF_MAGIC UINT32_C(0x43574252)

// Local helper exported only for the embedded snippets. No global malloc export is required.
EMSCRIPTEN_KEEPALIVE BrowserString *cweb_string_buffer(uint32_t length) {
    if (length > INT32_MAX) return NULL;
    BrowserString *buffer = malloc(sizeof(BrowserString) + length + 1);
    if (buffer) {
        buffer->length = length;
        buffer->text[length] = 0;
    }
    return buffer;
}

static void *web_text(BrowserString *string) {
    if (!string) return NULL;
    void *out = candle_rt_string_from_utf8(string->text, string->length);
    free(string);
    return out;
}

EMSCRIPTEN_KEEPALIVE void cweb_browser_error(BrowserString *string) {
    cw_error("StateError", string ? string->text : "Browser operation failed");
    free(string);
}

EMSCRIPTEN_KEEPALIVE void cweb_release_callback(void *handler) { cw_release(handler); }

EM_JS(void, web_init, (), {
    if (Module['cwWeb']) return;
    const decoder = new TextDecoder('utf-8', {ignoreBOM: true});
    const encoder = new TextEncoder();
    const refs = new Map();
    const jobs = new Map();
    let serial = 0;
    function next() {
        do { serial = serial === 2147483647 ? 1 : serial + 1; }
        while (refs.has(serial) || jobs.has(serial));
        return serial;
    }
    function string(s) {
        if (s == null) return 0;
        const bytes = encoder.encode(String(s));
        const p = _cweb_string_buffer(bytes.length);
        if (!p) throw new Error('Browser text exceeds available memory');
        HEAPU8.set(bytes, p + 4);
        return p;
    }
    function cancel(id) {
        const job = jobs.get(id);
        if (!job) return false;
        jobs.delete(id);
        try { job.cleanup(); }
        finally { _cweb_release_callback(job.handler); }
        return true;
    }
    Module['cwWeb'] = {
        // Copy before decoding. TextDecoder may reject SharedArrayBuffer-backed views.
        text(p, len) { return len ? decoder.decode(HEAPU8.slice(p, p + len)) : ""; },
        string,
        store(value) {
            if (value == null) return 0;
            const id = next();
            refs.set(id, value);
            return id;
        },
        get(id) {
            if (!refs.has(id)) throw new Error('Invalid browser handle');
            return refs.get(id);
        },
        context(id) {
            const element = this.get(id);
            if (typeof element.getContext !== "function")
                throw new Error('Expected an HTML canvas element for Canvas2D');
            const ctx = element.getContext('2d');
            if (!ctx) throw new Error('Canvas 2D context unavailable');
            return ctx;
        },
        drop(id) {
            const value = refs.get(id);
            refs.delete(id);
            // Run resource cleanup after the GC releases its heap lock.
            if (value && value.disposeCandleResource instanceof Function)
                queueMicrotask(() => value.disposeCandleResource());
        },
        // Copy views before returning to the event loop. Uploads must not expose an
        // unrelated prefix or suffix, nor be backed by shared or growing Wasm memory.
        snapshot(p, n) { return HEAPU8.slice(p, p + n); },
        completeBytes(future, owner, promise) {
            Promise.resolve(promise).then(bytes => {
                if (bytes && bytes.byteLength > 536870912)
                    throw new RangeError("Byte buffer exceeds 512 MiB");
                return this.store(bytes);
            }).then(id => _cweb_settle_bytes(future, owner, id, 0), err => {
                let message = 0;
                try { message = string(err && err.message || String(err)); } catch (_) {}
                _cweb_settle_bytes(future, owner, -1, message);
            });
        },
        guard(fn) {
            try { return fn(); }
            catch (error) {
                let message = 0;
                try { message = string(error && error.message || String(error)); } catch (_) {}
                _cweb_browser_error(message);
                return 0;
            }
        },
        register(handler, cleanup, element) {
            const id = next();
            jobs.set(id, {handler, cleanup, element});
            return id;
        },
        active(id) { return jobs.has(id); },
        cancel,
        prune(parent, includeSelf) {
            for (const [id, job] of jobs) {
                if (job.element && (includeSelf || parent !== job.element) &&
                    parent.contains(job.element)) cancel(id);
            }
        }
    };
});

static bool web_main(void) {
#ifdef __EMSCRIPTEN_PTHREADS__
    if (!emscripten_is_main_runtime_thread()) {
        cw_error("StateError", "Browser APIs are only available on the main thread");
        return false;
    }
#endif
    web_init();
    return true;
}

static void web_drop(void *payload) {
    const int id = ((BrowserRef *)payload)->id;
#ifdef __EMSCRIPTEN_PTHREADS__
    if (!emscripten_is_main_runtime_thread()) {
        MAIN_THREAD_ASYNC_EM_ASM({ Module['cwWeb'].drop($0); }, id);
        return;
    }
#endif
    EM_ASM({ Module['cwWeb'].drop($0); }, id);
}

static void web_trace(void *payload) {
    cw_mark(((BrowserRef *)payload)->body);
    cw_mark(((BrowserRef *)payload)->text);
}

static void *web_wrap(int id) {
    if (!id) return NULL;
    BrowserRef *value = cw_alloc(sizeof(BrowserRef), 3, web_trace, web_drop);
    value->magic = BROWSER_REF_MAGIC;
    value->id = id;
    return value;
}

static int web_id(void *value) {
    if (!value) return 0;
    const BrowserRef *ref = value;
    return ref->magic == BROWSER_REF_MAGIC ? ref->id : -1;
}

#include "browser_bytes.h"

static void *web_response(int id);
enum { EVENT = 0, TIMER = 1, FRAME = 2, FETCH = 3, SOCKET_TEXT = 4, SOCKET_BYTES = 5 };

// Hold an additional root during dispatch so that a handler may cancel itself.
EMSCRIPTEN_KEEPALIVE void cweb_dispatch(void *handler, int kind, int payload, double timestamp) {
    cw_retain(handler);
    void *address = candle_rt_closure_function(handler);
    if (address && (kind == EVENT || kind == FETCH)) {
        void *object = kind == FETCH ? web_response(payload) : web_wrap(payload);
        cw_retain(object);
        ((void (*)(void *, void *))address)(handler, object);
        cw_release(object);
    } else if (address && (kind == SOCKET_TEXT || kind == SOCKET_BYTES)) {
        void *value = kind == SOCKET_TEXT ? web_text((BrowserString *)(uintptr_t)payload)
                                         : web_adopt_bytes(payload);
        cw_retain(value);
        ((void (*)(void *, void *))address)(handler, value);
        cw_release(value);
    } else if (address && kind == TIMER) {
        ((void (*)(void *))address)(handler);
    } else if (address && kind == FRAME) {
        ((void (*)(void *, double))address)(handler, timestamp);
    }
    if (candle_rt_exception_has()) {
        candle_rt_exception_report_unhandled();
        if (candle_rt_exception_has()) candle_rt_exception_take();
    }
    cw_release(handler);
}

static int64_t web_registration(int id, void *handler) {
    if (id > 0) cw_retain(handler);
    return id;
}

static int web_timeout(int64_t ms) {
    if (ms < 0 || ms > INT32_MAX) {
        cw_error("StateError", "Browser delay is outside the supported range");
        return -1;
    }
    return (int)ms;
}

#include "browser_dom.h"
#include "browser_canvas.h"
#include "browser_fetch.h"

#include "browser_interop.h"
#include "browser_files.h"
#include "browser_socket.h"
#include "browser_compute.h"
#include "browser_devices.h"

// Browser entry arguments are supplied by the embedding page, never inferred
// from arbitrary URL parameters or from the user's local machine.
void *candle_rt_argv(uint32_t type) {
    void *args = candle_rt_list_new(type, true);
    cw_retain(args);
    int n = EM_ASM_INT({ return (Module['candleArgs'] || []).length; });
    web_init();
    for (int i=0; i<=n; i++) {
        BrowserString *p=(BrowserString *)(uintptr_t)EM_ASM_INT({
            return Module['cwWeb'].string($0 ? Module['candleArgs'][$0-1] : "candle");
        },i);
        candle_rt_list_add(args,(uintptr_t)web_text(p));
    }
    cw_release(args);
    return args;
}
