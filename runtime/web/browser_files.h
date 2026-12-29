// OPFS paths remain inside the site's origin. Local files are read only through
// a browser file input explicitly supplied by the calling application.
EM_JS(int, web_has_opfs, (), {
    return !!(globalThis.navigator && navigator.storage && navigator.storage.getDirectory);
});

bool cweb_has_opfs(void) { return web_main() && web_has_opfs(); }

EM_JS(void, web_file, (void *future, int op, const char *p, int n, const uint8_t *b, int bn,
                       int node, int index), {
    const api = Module['cwWeb'];
    async function read(file) {
        if (file.size > 536870912) throw new RangeError('File exceeds 512 MiB');
        return new Uint8Array(await file.arrayBuffer());
    }
    async function perform() {
        if (op === 4) {
            const files = api.get(node).files;
            if (!files || !files[index]) throw new Error('No file selected at the specified index');
            return await read(files[index]);
        }
        const parts = api.text(p, n).split('/');
        if (parts.some(s => !s || s === '.' || s === '..' ||
                           s.includes(String.fromCharCode(92)) || s.includes(String.fromCharCode(0))))
            throw new Error('Use a relative OPFS path with nonempty names and no dot segments');
        const name = parts.pop();
        if (!navigator.storage || !navigator.storage.getDirectory)
            throw new Error('Origin private file storage is unavailable for this page');
        const data = op === 1 ? api.snapshot(b, bn) : null;
        try {
            let dir = await navigator.storage.getDirectory();
            for (const part of parts) dir = await dir.getDirectoryHandle(part, {create:op === 1});
            const file = await dir.getFileHandle(name, {create:op === 1});
            if (op === 0) return await read(await file.getFile());
            if (op === 1) {
                const writer = await file.createWritable();
                try {
                    await writer.write(data);
                    await writer.close();
                } catch (e) {
                    try { await writer.abort(); } catch (_) {}
                    throw e;
                }
            } else if (op === 3) {
                await dir.removeEntry(name);
            } else if (op !== 2) throw new Error('Unknown OPFS operation');
            return new Uint8Array();
        } catch (err) {
            if ((op === 2 || op === 3) && err.name === 'NotFoundError') return null;
            throw err;
        }
    }
    api.completeBytes(future, 0, perform());
});

void *cweb_file(int64_t operation, void *path, void *input, int64_t offset, int64_t length) {
    if (!web_main()) return NULL;
    uint8_t *bytes = operation == 1 ? web_input(input, offset, length) : NULL;
    if (operation == 1 && !bytes) return NULL;
    if (operation == 4 && (offset < 0 || offset > INT32_MAX)) {
        cw_error("RangeError", "Invalid file index");
        return NULL;
    }
    void *future = cw_future_new();
    web_file(future, (int)operation, WEB_TEXT(path), bytes, (int)length,
             operation == 4 ? web_id(input) : 0, (int)offset);
    return future;
}

EM_JS(BrowserString *, web_file_name, (int id, int index), {
    const api = Module['cwWeb'];
    return api.guard(() => {
        const files = api.get(id).files;
        if (!files) throw new Error('Expected an input of type file');
        return files[index] ? api.string(files[index].name) : 0;
    });
});

void *cweb_file_name(void *node, int64_t index) {
    if (!web_main() || index < 0 || index > INT32_MAX) return NULL;
    return web_text(web_file_name(web_id(node), (int)index));
}

EM_JS(void, web_download, (const char *p, int n, const char *t, int tn, const uint8_t *b, int bn), {
    const api = Module['cwWeb'];
    api.guard(() => {
        const link = document.createElement('a');
        const blob = new Blob([api.snapshot(b, bn)], {type:api.text(t, tn)});
        link.download = api.text(p, n);
        const url = URL.createObjectURL(blob);
        try {
            link.href = url;
            document.body.appendChild(link);
            link.click();
        } finally {
            link.remove();
            setTimeout(() => URL.revokeObjectURL(url), 1000);
        }
    });
});

void cweb_download(void *name, void *type, void *storage, int64_t offset, int64_t length) {
    if (!web_main()) return;
    uint8_t *bytes = web_input(storage, offset, length);
    if (bytes) web_download(WEB_TEXT(name), WEB_TEXT(type), bytes, (int)length);
}
