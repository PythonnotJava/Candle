// Dedicated worker. One Wasm instance and, on isolated pages, one pthread
// pool per worker. Legacy integer exports are deliberately single-use.
"use strict";
(() => {
    let ready = false, request;
    const diagnostics = [];
    function fail(error) {
        if (!request) return;
        const message = String(error && error.message || error || "Worker computation failed");
        const reason = diagnostics.length ? diagnostics.join("\n") :
            message === "unreachable" ? "uncaught exception or Wasm trap" : message;
        self.postMessage({id:request.id, error:"Web.compute(" + request.name + ") failed: " + reason});
        request = null;
    }
    function runCandleJob() {
        const {name, args, bytes, id} = request;
        const runtime = self.Module;
        const fn = runtime.cwInstance()[name];
        if (typeof fn !== "function") throw new Error("Missing export " + name);
        if (bytes instanceof Uint8Array) {
            runtime.cwInput = bytes;
            runtime.cwProgress = progress => self.postMessage({id, progress});
            fn();
            runtime.cwProgress = null;
            const result = runtime.cwResult;
            runtime.cwResult = null;
            if (!(result instanceof Uint8Array)) throw new Error("Missing worker output");
            self.postMessage({id, bytes:result}, [result.buffer]);
        } else {
            const value = fn(...args);
            if (typeof value !== "bigint") throw new Error("Expected a Candle int result");
            self.postMessage({value});
        }
        request = null;
    }
    self.addEventListener("unhandledrejection", event => {
        event.preventDefault();
        fail(event.reason);
    });
    self.onmessage = event => {
        request = event.data;
        diagnostics.length = 0;
        try {
            const { script, threads } = request;
            const expected = new URL(threads > 1 ? "main.mt.js" : "main.js", self.location.href);
            if (script !== expected.href) throw new Error("Unexpected runtime URL");
            if (ready) { runCandleJob(); return; }
            self.Module = {
                INITIAL_MEMORY: (12 + threads) * 1048576,
                candleScriptURL: script,
                candleThreads: threads,
                mainScriptUrlOrBlob: script,
                locateFile: path => new URL(path, script).href,
                printErr(text) {
                    if (diagnostics.length < 8) diagnostics.push(String(text).slice(0, 2048));
                },
                onAbort: fail,
                onRuntimeInitialized() {
                    ready = true;
                    try { runCandleJob(); } catch (error) { fail(error); }
                }
            };
            self.importScripts(script);
        } catch (error) { fail(error); }
    };
})();
