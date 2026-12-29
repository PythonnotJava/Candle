// DOM and browser event bridge. Numeric opcodes match lib/web/dom.candle.
EM_JS(int, web_element, (int op, const char *name, int len), {
    const api = Module['cwWeb'];
    return api.guard(() => {
        const key = api.text(name, len);
        switch (op) {
            case 0:
                if (!document.body) throw new Error('No document body. Start Candle after the page body is loaded.');
                return api.store(document.body);
            case 1: return api.store(document.createElement(key));
            case 2: return api.store(document.getElementById(key));
            case 3: return api.store(document.querySelector(key));
            default: throw new Error('Unknown element operation');
        }
    });
});

void *cweb_element(int64_t op, void *name) {
    return web_main() ? web_wrap(web_element((int)op, WEB_TEXT(name))) : NULL;
}

EM_JS(BrowserString *, web_dom_read, (int id, int op, const char *p, int len), {
    const api = Module['cwWeb'];
    return api.guard(() => {
        if (op === 4) return api.string(document.title);
        const el = api.get(id);
        const name = api.text(p, len);
        switch (op) {
            case 0: return api.string(el.textContent || "");
            case 1: return api.string(el.value || "");
            case 2: return api.string(el.getAttribute(name) || "");
            case 3: return api.string(el.style.getPropertyValue(name));
            default: throw new Error('Unknown DOM read');
        }
    });
});

void *cweb_dom_read(void *node, int64_t op, void *key) {
    return web_main() ? web_text(web_dom_read(web_id(node), (int)op, WEB_TEXT(key))) : NULL;
}

EM_JS(void, web_dom_write, (int id, int op, const char *k, int kn, const char *v, int vn), {
    const api = Module['cwWeb'];
    api.guard(() => {
        const key = api.text(k, kn), value = api.text(v, vn);
        if (op === 7) { document.title = value; return; }
        const el = api.get(id);
        switch (op) {
            case 0: api.prune(el, false); el.textContent = value; break;
            case 1: el.value = value; break;
            case 2: el.setAttribute(key, value); break;
            case 3: el.removeAttribute(key); break;
            case 4: el.style.setProperty(key, value); break;
            case 5: el.classList.add(key); break;
            case 6: el.classList.remove(key); break;
            default: throw new Error('Unknown DOM write');
        }
    });
});

void cweb_dom_write(void *node, int64_t op, void *key, void *value) {
    if (web_main()) web_dom_write(web_id(node), (int)op, WEB_TEXT(key), WEB_TEXT(value));
}

EM_JS(void, web_tree, (int id, int op, int child), {
    const api = Module['cwWeb'];
    api.guard(() => {
        const el = api.get(id);
        switch (op) {
            case 0: el.appendChild(api.get(child)); break;
            case 1: api.prune(el, true); el.remove(); break;
            case 2: api.prune(el, false); el.replaceChildren(); break;
            case 3: el.focus(); break;
            case 4: el.click(); break;
            default: throw new Error('Unknown DOM tree operation');
        }
    });
});

void cweb_tree(void *node, int64_t op, void *child) {
    if (web_main()) web_tree(web_id(node), (int)op, web_id(child));
}

EM_JS(int, web_listen, (int el, const char *p, int len, int once, void *handler), {
    const api = Module['cwWeb'];
    return api.guard(() => {
        const node = api.get(el), name = api.text(p, len);
        let id;
        function listener(ev) {
            if (!api.active(id)) return;
            const target = ev.target || {};
            const snapshot = {
                strings: [ev.type, target.value || "", ev.key || "", target.id || ""],
                coords: [ev.clientX || 0, ev.clientY || 0, ev.offsetX || 0, ev.offsetY || 0, ev.button || 0],
                ev
            };
            try { _cweb_dispatch(handler, 0, api.store(snapshot), 0); }
            finally {
                snapshot.ev = null;
                if (once) api.cancel(id);
            }
        }
        node.addEventListener(name, listener, {once: !!once});
        id = api.register(handler, () => node.removeEventListener(name, listener), node);
        return id;
    });
});

int64_t cweb_listen(void *node, void *name, bool once, void *handler) {
    if (!web_main()) return 0;
    return web_registration(web_listen(web_id(node), WEB_TEXT(name), once, handler), handler);
}

EM_JS(BrowserString *, web_event_text, (int id, int field), {
    const api = Module['cwWeb'];
    return api.guard(() => api.string(api.get(id).strings[field] || ""));
});

void *cweb_event_text(void *event, int64_t field) {
    return web_main() ? web_text(web_event_text(web_id(event), (int)field)) : NULL;
}

EM_JS(double, web_event_number, (int id, int field), {
    const api = Module['cwWeb'];
    return api.guard(() => api.get(id).coords[field] || 0);
});

double cweb_event_number(void *event, int64_t field) {
    return web_main() ? web_event_number(web_id(event), (int)field) : 0;
}
int64_t cweb_event_button(void *event) { return (int64_t)cweb_event_number(event, 4); }

EM_JS(void, web_event_action, (int id, int stop), {
    const api = Module['cwWeb'];
    api.guard(() => {
        const ev = api.get(id).ev;
        if (!ev) throw new Error('The event dispatch has finished');
        if (stop) ev.stopPropagation(); else ev.preventDefault();
    });
});

void cweb_event_action(void *event, bool stop) {
    if (web_main()) web_event_action(web_id(event), stop);
}

EM_JS(int, web_subscription, (int id, int cancel), {
    const api = Module['cwWeb'];
    return api.guard(() => cancel ? api.cancel(id) : api.active(id));
});

bool cweb_subscription(int64_t id, bool cancel) {
    return web_main() && id > 0 && id <= INT32_MAX && web_subscription((int)id, cancel);
}

EM_JS(int, web_timer, (int ms, int repeat, int frame, void *handler), {
    const api = Module['cwWeb'];
    return api.guard(() => {
        let id;
        function fire(time) {
            if (!api.active(id)) return;
            try { _cweb_dispatch(handler, frame ? 2 : 1, 0, time || 0); }
            finally { if (!repeat) api.cancel(id); }
        }
        const timer = frame ? requestAnimationFrame(fire) :
            repeat ? setInterval(fire, ms) : setTimeout(fire, ms);
        id = api.register(handler, () => {
            if (frame) cancelAnimationFrame(timer);
            else if (repeat) clearInterval(timer);
            else clearTimeout(timer);
        });
        return id;
    });
});

int64_t cweb_timer(int64_t milliseconds, bool repeat, void *handler) {
    if (!web_main()) return 0;
    int ms = web_timeout(milliseconds);
    if (ms < 0) return 0;
    return web_registration(web_timer(ms, repeat, 0, handler), handler);
}

int64_t cweb_frame(void *handler) {
    if (!web_main()) return 0;
    return web_registration(web_timer(0, 0, 1, handler), handler);
}

EM_JS(BrowserString *, web_storage_get, (int session, const char *k, int n), {
    const api = Module['cwWeb'];
    return api.guard(() => api.string((session ? sessionStorage : localStorage).getItem(api.text(k, n))));
});

void *cweb_storage_get(bool session, void *key) {
    return web_main() ? web_text(web_storage_get(session, WEB_TEXT(key))) : NULL;
}

EM_JS(void, web_storage_write, (int session, int op, const char *k, int kn, const char *v, int vn), {
    const api = Module['cwWeb'];
    api.guard(() => {
        const storage = session ? sessionStorage : localStorage;
        const key = api.text(k, kn);
        switch (op) {
            case 0: storage.setItem(key, api.text(v, vn)); break;
            case 1: storage.removeItem(key); break;
            case 2: storage.clear(); break;
            default: throw new Error('Unknown storage operation');
        }
    });
});

void cweb_storage_write(bool session, int64_t op, void *key, void *value) {
    if (web_main()) web_storage_write(session, (int)op, WEB_TEXT(key), WEB_TEXT(value));
}

// Read-only location access. Search parameters are decoded by URLSearchParams.
EM_JS(BrowserString *, web_location, (int field, const char *p, int n), {
    const api = Module['cwWeb'];
    return api.guard(() => {
        if (field === 0) return api.string(location.href);
        if (field === 1) return api.string(location.origin);
        return api.string(new URLSearchParams(location.search).get(api.text(p, n)));
    });
});

void *cweb_location(int64_t field, void *name) {
    return web_main() ? web_text(web_location((int)field, WEB_TEXT(name))) : NULL;
}
