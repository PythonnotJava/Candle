// Binary WebSocket messages are ArrayBuffers. This keeps text and bytes ordered
// without starting asynchronous Blob conversions for individual messages.
EM_JS(int, web_socket, (const char *p, int n, const char *proto, int pn), {
    const api = Module['cwWeb'];
    return api.guard(() => {
        const url = api.text(p, n), protocol = api.text(proto, pn);
        const ws = protocol ? new WebSocket(url, protocol) : new WebSocket(url);
        ws.binaryType = 'arraybuffer';
        const state = {
            ws, listeners:new Set(), code:0, reason:"", dropped:false,
            disposeCandleResource() {
                this.dropped = true;
                if (!this.listeners.size && ws.readyState < 2) ws.close();
            }
        };
        ws.addEventListener('close', event => {
            state.code = event.code;
            state.reason = event.reason;
            // Complete all close callbacks before releasing their captured roots.
            setTimeout(() => {
                for (const id of state.listeners) api.cancel(id);
            }, 0);
        }, {once:true});
        return api.store(state);
    });
});

void *cweb_socket(void *url, void *protocol) {
    return web_main() ? web_wrap(web_socket(WEB_TEXT(url), WEB_TEXT(protocol))) : NULL;
}

EM_JS(int, web_socket_listen, (int socket, int kind, void *handler), {
    const api = Module['cwWeb'];
    return api.guard(() => {
        const state = api.get(socket), ws = state.ws;
        if (ws.readyState === 3) throw new Error('Cannot register a listener on a closed WebSocket');
        const name = ['open','message','message','error','close'][kind];
        let id;
        function listener(event) {
            if (!api.active(id)) return;
            const text = typeof event.data === 'string';
            if (kind === 1) {
                if (text) _cweb_dispatch(handler, 4, api.string(event.data), 0);
            } else if (kind === 2) {
                if (!text) {
                    if (event.data.byteLength > 536870912) {
                        ws.close(4009, 'Message exceeds the Candle byte limit');
                        return;
                    }
                    _cweb_dispatch(handler, 5, api.store(new Uint8Array(event.data)), 0);
                }
            } else {
                try { _cweb_dispatch(handler, 1, 0, 0); }
                finally { if (kind === 0 || kind === 4) api.cancel(id); }
            }
        }
        ws.addEventListener(name, listener);
        id = api.register(handler, () => {
            ws.removeEventListener(name, listener);
            state.listeners.delete(id);
            if (state.dropped && !state.listeners.size && ws.readyState < 2) ws.close();
        });
        state.listeners.add(id);
        return id;
    });
});

static int64_t socket_listener(void *socket, int kind, void *handler) {
    if (!web_main()) return 0;
    int id = web_socket_listen(web_id(socket), kind, handler);
    return web_registration(id, handler);
}

int64_t cweb_socket_event(void *socket, int64_t kind, void *handler) {
    if (kind != 0 && kind != 3 && kind != 4) {
        cw_error("RangeError", "Unknown WebSocket event");
        return 0;
    }
    return socket_listener(socket, (int)kind, handler);
}

int64_t cweb_socket_text(void *socket, void *handler) {
    return socket_listener(socket, 1, handler);
}

int64_t cweb_socket_bytes(void *socket, void *handler) {
    return socket_listener(socket, 2, handler);
}

EM_JS(void, web_socket_action, (int socket, int code, const uint8_t *p, int n), {
    const api = Module['cwWeb'];
    api.guard(() => {
        const ws = api.get(socket).ws;
        if (code > 0) { ws.close(code, api.text(p, n)); return; }
        if (ws.readyState !== 1) throw new Error('WebSocket is not open');
        ws.send(code ? api.snapshot(p, n) : api.text(p, n));
    });
});

void cweb_socket_send(void *socket, void *text) {
    if (web_main()) web_socket_action(web_id(socket), 0, (const uint8_t *)WEB_TEXT(text));
}

void cweb_socket_send_bytes(void *socket, void *storage, int64_t offset, int64_t length) {
    if (!web_main()) return;
    uint8_t *data = web_input(storage, offset, length);
    if (data) web_socket_action(web_id(socket), -1, data, (int)length);
}

void cweb_socket_close(void *socket, int64_t code, void *reason) {
    if (!web_main()) return;
    if (code != 1000 && (code < 3000 || code > 4999)) {
        cw_error("RangeError", "WebSocket close code must be 1000 or 3000 through 4999");
        return;
    }
    web_socket_action(web_id(socket), (int)code, (const uint8_t *)WEB_TEXT(reason));
}

EM_JS(double, web_socket_number, (int id, int field), {
    const api = Module['cwWeb'];
    return api.guard(() => {
        const state = api.get(id);
        return field === 0 ? state.ws.readyState : field === 1 ? state.ws.bufferedAmount : state.code;
    });
});

int64_t cweb_socket_number(void *socket, int64_t field) {
    return web_main() ? (int64_t)web_socket_number(web_id(socket), (int)field) : 0;
}

EM_JS(BrowserString *, web_socket_string, (int id, int field), {
    const api = Module['cwWeb'];
    return api.guard(() => {
        const state = api.get(id);
        return api.string(field === 0 ? state.ws.url : field === 1 ? state.ws.protocol : state.reason);
    });
});

void *cweb_socket_string(void *socket, int64_t field) {
    return web_main() ? web_text(web_socket_string(web_id(socket), (int)field)) : NULL;
}
