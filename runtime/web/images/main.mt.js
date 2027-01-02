/*! Copyright (c) 2010-2014 Emscripten authors, see AUTHORS file.

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in
all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN
THE SOFTWARE. */
function GROWABLE_HEAP_I8() {
  if (wasmMemory.buffer != HEAP8.buffer) {
    updateMemoryViews();
  }
  return HEAP8;
}
function GROWABLE_HEAP_U8() {
  if (wasmMemory.buffer != HEAP8.buffer) {
    updateMemoryViews();
  }
  return HEAPU8;
}
function GROWABLE_HEAP_I16() {
  if (wasmMemory.buffer != HEAP8.buffer) {
    updateMemoryViews();
  }
  return HEAP16;
}
function GROWABLE_HEAP_I32() {
  if (wasmMemory.buffer != HEAP8.buffer) {
    updateMemoryViews();
  }
  return HEAP32;
}
function GROWABLE_HEAP_U32() {
  if (wasmMemory.buffer != HEAP8.buffer) {
    updateMemoryViews();
  }
  return HEAPU32;
}
function GROWABLE_HEAP_F32() {
  if (wasmMemory.buffer != HEAP8.buffer) {
    updateMemoryViews();
  }
  return HEAPF32;
}
function GROWABLE_HEAP_F64() {
  if (wasmMemory.buffer != HEAP8.buffer) {
    updateMemoryViews();
  }
  return HEAPF64;
}
var Module = typeof Module != "undefined" ? Module : {};
var ENVIRONMENT_IS_WEB = typeof window == "object";
var ENVIRONMENT_IS_WORKER = typeof importScripts == "function";
var ENVIRONMENT_IS_NODE = typeof process == "object" && typeof process.versions == "object" && typeof process.versions.node == "string";
var ENVIRONMENT_IS_PTHREAD = ENVIRONMENT_IS_WORKER && self.name == "em-pthread";
Module["cwInstance"] = function() {
  return wasmExports;
};
Module["cwHeap"] = function() {
  return GROWABLE_HEAP_U8();
};
Module["cwMemory"] = function() {
  return wasmMemory;
};
var moduleOverrides = Object.assign({}, Module);
var arguments_ = [];
var thisProgram = "./this.program";
var quit_ = (status, toThrow) => {
  throw toThrow;
};
var _scriptName = (typeof document != "undefined") ? document.currentScript?.src : undefined;
if (ENVIRONMENT_IS_WORKER) {
  _scriptName = self.location.href;
}
var scriptDirectory = "";
function locateFile(path) {
  if (Module["locateFile"]) {
    return Module["locateFile"](path, scriptDirectory);
  }
  return scriptDirectory + path;
}
var readAsync, readBinary;
if (ENVIRONMENT_IS_WEB || ENVIRONMENT_IS_WORKER) {
  if (ENVIRONMENT_IS_WORKER) {
    scriptDirectory = self.location.href;
  } else if (typeof document != "undefined" && document.currentScript) {
    scriptDirectory = document.currentScript.src;
  }
  if (scriptDirectory.startsWith("blob:")) {
    scriptDirectory = "";
  } else {
    scriptDirectory = scriptDirectory.substr(0, scriptDirectory.replace(/[?#].*/, "").lastIndexOf("/") + 1);
  }
  {
    if (ENVIRONMENT_IS_WORKER) {
      readBinary = url => {
        var xhr = new XMLHttpRequest;
        xhr.open("GET", url, false);
        xhr.responseType = "arraybuffer";
        xhr.send(null);
        return new Uint8Array(/** @type{!ArrayBuffer} */ (xhr.response));
      };
    }
    readAsync = url => fetch(url, {
      credentials: "same-origin"
    }).then(response => {
      if (response.ok) {
        return response.arrayBuffer();
      }
      return Promise.reject(new Error(response.status + " : " + response.url));
    });
  }
} else // end include: web_or_worker_shell_read.js
{}
var out = Module["print"] || console.log.bind(console);
var err = Module["printErr"] || console.error.bind(console);
Object.assign(Module, moduleOverrides);
moduleOverrides = null;
if (Module["arguments"]) arguments_ = Module["arguments"];
if (Module["thisProgram"]) thisProgram = Module["thisProgram"];
if (Module["quit"]) quit_ = Module["quit"];
if (ENVIRONMENT_IS_PTHREAD) {
  var wasmPromiseResolve;
  var wasmPromiseReject;
  var initializedJS = false;
  function threadPrintErr(...args) {
    var text = args.join(" ");
    console.error(text);
  }
  if (!Module["printErr"]) err = threadPrintErr;
  function threadAlert(...args) {
    var text = args.join(" ");
    postMessage({
      cmd: "alert",
      text: text,
      threadId: _pthread_self()
    });
  }
  self.alert = threadAlert;
  Module["instantiateWasm"] = (info, receiveInstance) => new Promise((resolve, reject) => {
    wasmPromiseResolve = module => {
      var instance = new WebAssembly.Instance(module, getWasmImports());
      receiveInstance(instance);
      resolve();
    };
    wasmPromiseReject = reject;
  });
  self.onunhandledrejection = e => {
    throw e.reason || e;
  };
  function handleMessage(e) {
    try {
      var msgData = e["data"];
      var cmd = msgData["cmd"];
      if (cmd === "load") {
        let messageQueue = [];
        self.onmessage = e => messageQueue.push(e);
        self.startWorker = instance => {
          postMessage({
            "cmd": "loaded"
          });
          for (let msg of messageQueue) {
            handleMessage(msg);
          }
          self.onmessage = handleMessage;
        };
        for (const handler of msgData["handlers"]) {
          if (!Module[handler] || Module[handler].proxy) {
            Module[handler] = (...args) => {
              postMessage({
                cmd: "callHandler",
                handler: handler,
                args: args
              });
            };
            if (handler == "print") out = Module[handler];
            if (handler == "printErr") err = Module[handler];
          }
        }
        wasmMemory = msgData["wasmMemory"];
        updateMemoryViews();
        wasmPromiseResolve(msgData["wasmModule"]);
      } else if (cmd === "run") {
        __emscripten_thread_init(msgData["pthread_ptr"], /*is_main=*/ 0, /*is_runtime=*/ 0, /*can_block=*/ 1, 0, 0);
        __emscripten_thread_mailbox_await(msgData["pthread_ptr"]);
        establishStackSpace();
        PThread.receiveObjectTransfer(msgData);
        PThread.threadInitTLS();
        if (!initializedJS) {
          initializedJS = true;
        }
        try {
          invokeEntryPoint(msgData["start_routine"], msgData["arg"]);
        } catch (ex) {
          if (ex != "unwind") {
            throw ex;
          }
        }
      } else if (cmd === "cancel") {
        if (_pthread_self()) {
          __emscripten_thread_exit(-1);
        }
      } else if (msgData.target === "setimmediate") {} else // no-op
      if (cmd === "checkMailbox") {
        if (initializedJS) {
          checkMailbox();
        }
      } else if (cmd) {
        err(`worker: received unknown command ${cmd}`);
        err(msgData);
      }
    } catch (ex) {
      __emscripten_thread_crashed();
      throw ex;
    }
  }
  self.onmessage = handleMessage;
}
var wasmBinary;
if (Module["wasmBinary"]) wasmBinary = Module["wasmBinary"];
var wasmMemory;
var wasmModule;
var ABORT = false;
var EXITSTATUS;
var /** @type {!Int8Array} */ HEAP8, /** @type {!Uint8Array} */ HEAPU8, /** @type {!Int16Array} */ HEAP16, /** @type {!Uint16Array} */ HEAPU16, /** @type {!Int32Array} */ HEAP32, /** @type {!Uint32Array} */ HEAPU32, /** @type {!Float32Array} */ HEAPF32, /* BigInt64Array type is not correctly defined in closure
/** not-@type {!BigInt64Array} */ HEAP64, /* BigUInt64Array type is not correctly defined in closure
/** not-t@type {!BigUint64Array} */ HEAPU64, /** @type {!Float64Array} */ HEAPF64;
function updateMemoryViews() {
  var b = wasmMemory.buffer;
  Module["HEAP8"] = HEAP8 = new Int8Array(b);
  Module["HEAP16"] = HEAP16 = new Int16Array(b);
  Module["HEAPU8"] = HEAPU8 = new Uint8Array(b);
  Module["HEAPU16"] = HEAPU16 = new Uint16Array(b);
  Module["HEAP32"] = HEAP32 = new Int32Array(b);
  Module["HEAPU32"] = HEAPU32 = new Uint32Array(b);
  Module["HEAPF32"] = HEAPF32 = new Float32Array(b);
  Module["HEAPF64"] = HEAPF64 = new Float64Array(b);
  Module["HEAP64"] = HEAP64 = new BigInt64Array(b);
  Module["HEAPU64"] = HEAPU64 = new BigUint64Array(b);
}
if (!ENVIRONMENT_IS_PTHREAD) {
  if (Module["wasmMemory"]) {
    wasmMemory = Module["wasmMemory"];
  } else {
    var INITIAL_MEMORY = Module["INITIAL_MEMORY"] || 12582912;
    wasmMemory = new WebAssembly.Memory({
      "initial": INITIAL_MEMORY / 65536,
      "maximum": 2147483648 / 65536,
      "shared": true
    });
    if (!(wasmMemory.buffer instanceof SharedArrayBuffer)) {
      err("requested a shared WebAssembly.Memory but the returned buffer is not a SharedArrayBuffer, indicating that while the browser has SharedArrayBuffer it does not have WebAssembly threads support - you may need to set a flag");
      if (ENVIRONMENT_IS_NODE) {
        err("(on node you may need: --experimental-wasm-threads --experimental-wasm-bulk-memory and/or recent version)");
      }
      throw Error("bad memory");
    }
  }
  updateMemoryViews();
}
var __ATPRERUN__ = [];
var __ATINIT__ = [];
var __ATPOSTRUN__ = [];
var runtimeInitialized = false;
function preRun() {
  if (Module["preRun"]) {
    if (typeof Module["preRun"] == "function") Module["preRun"] = [ Module["preRun"] ];
    while (Module["preRun"].length) {
      addOnPreRun(Module["preRun"].shift());
    }
  }
  callRuntimeCallbacks(__ATPRERUN__);
}
function initRuntime() {
  runtimeInitialized = true;
  if (ENVIRONMENT_IS_PTHREAD) return;
  callRuntimeCallbacks(__ATINIT__);
}
function postRun() {
  if (ENVIRONMENT_IS_PTHREAD) return;
  if (Module["postRun"]) {
    if (typeof Module["postRun"] == "function") Module["postRun"] = [ Module["postRun"] ];
    while (Module["postRun"].length) {
      addOnPostRun(Module["postRun"].shift());
    }
  }
  callRuntimeCallbacks(__ATPOSTRUN__);
}
function addOnPreRun(cb) {
  __ATPRERUN__.unshift(cb);
}
function addOnInit(cb) {
  __ATINIT__.unshift(cb);
}
function addOnPostRun(cb) {
  __ATPOSTRUN__.unshift(cb);
}
var runDependencies = 0;
var runDependencyWatcher = null;
var dependenciesFulfilled = null;
function addRunDependency(id) {
  runDependencies++;
  Module["monitorRunDependencies"]?.(runDependencies);
}
function removeRunDependency(id) {
  runDependencies--;
  Module["monitorRunDependencies"]?.(runDependencies);
  if (runDependencies == 0) {
    if (runDependencyWatcher !== null) {
      clearInterval(runDependencyWatcher);
      runDependencyWatcher = null;
    }
    if (dependenciesFulfilled) {
      var callback = dependenciesFulfilled;
      dependenciesFulfilled = null;
      callback();
    }
  }
}
/** @param {string|number=} what */ function abort(what) {
  Module["onAbort"]?.(what);
  what = "Aborted(" + what + ")";
  err(what);
  ABORT = true;
  EXITSTATUS = 1;
  what += ". Build with -sASSERTIONS for more info.";
  /** @suppress {checkTypes} */ var e = new WebAssembly.RuntimeError(what);
  throw e;
}
var dataURIPrefix = "data:application/octet-stream;base64,";
/**
 * Indicates whether filename is a base64 data URI.
 * @noinline
 */ var isDataURI = filename => filename.startsWith(dataURIPrefix);
function findWasmBinary() {
  var f = "main.mt.wasm";
  if (!isDataURI(f)) {
    return locateFile(f);
  }
  return f;
}
var wasmBinaryFile;
function getBinarySync(file) {
  if (file == wasmBinaryFile && wasmBinary) {
    return new Uint8Array(wasmBinary);
  }
  if (readBinary) {
    return readBinary(file);
  }
  throw "both async and sync fetching of the wasm failed";
}
function getBinaryPromise(binaryFile) {
  if (!wasmBinary) {
    return readAsync(binaryFile).then(response => new Uint8Array(/** @type{!ArrayBuffer} */ (response)), // Fall back to getBinarySync if readAsync fails
    () => getBinarySync(binaryFile));
  }
  return Promise.resolve().then(() => getBinarySync(binaryFile));
}
function instantiateArrayBuffer(binaryFile, imports, receiver) {
  return getBinaryPromise(binaryFile).then(binary => WebAssembly.instantiate(binary, imports)).then(receiver, reason => {
    err(`failed to asynchronously prepare wasm: ${reason}`);
    abort(reason);
  });
}
function instantiateAsync(binary, binaryFile, imports, callback) {
  if (!binary && typeof WebAssembly.instantiateStreaming == "function" && !isDataURI(binaryFile) && typeof fetch == "function") {
    return fetch(binaryFile, {
      credentials: "same-origin"
    }).then(response => {
      /** @suppress {checkTypes} */ var result = WebAssembly.instantiateStreaming(response, imports);
      return result.then(callback, function(reason) {
        err(`wasm streaming compile failed: ${reason}`);
        err("falling back to ArrayBuffer instantiation");
        return instantiateArrayBuffer(binaryFile, imports, callback);
      });
    });
  }
  return instantiateArrayBuffer(binaryFile, imports, callback);
}
function getWasmImports() {
  assignWasmImports();
  return {
    "env": wasmImports,
    "wasi_snapshot_preview1": wasmImports
  };
}
function createWasm() {
  var info = getWasmImports();
  /** @param {WebAssembly.Module=} module*/ function receiveInstance(instance, module) {
    wasmExports = instance.exports;
    registerTLSInit(wasmExports["_emscripten_tls_init"]);
    wasmTable = wasmExports["__indirect_function_table"];
    addOnInit(wasmExports["__wasm_call_ctors"]);
    wasmModule = module;
    removeRunDependency("wasm-instantiate");
    return wasmExports;
  }
  addRunDependency("wasm-instantiate");
  function receiveInstantiationResult(result) {
    receiveInstance(result["instance"], result["module"]);
  }
  if (Module["instantiateWasm"]) {
    try {
      return Module["instantiateWasm"](info, receiveInstance);
    } catch (e) {
      err(`Module.instantiateWasm callback failed with error: ${e}`);
      return false;
    }
  }
  if (!wasmBinaryFile) wasmBinaryFile = findWasmBinary();
  instantiateAsync(wasmBinary, wasmBinaryFile, info, receiveInstantiationResult);
  return {};
}
var ASM_CONSTS = {
  18088: () => {
    Module["candlePending"] = true;
  },
  18122: $0 => {
    Module["candleComplete"]($0);
  },
  18156: $0 => {
    const api = Module["cwWeb"];
    api.guard(() => api.get($0).cancel());
  },
  18228: ($0, $1) => {
    const jobs = Module["cwComputeJobs"];
    const cancel = jobs && jobs.get($1);
    if (cancel) {
      cancel.outer = $0;
      jobs.set($0, cancel);
    }
  },
  18364: $0 => {
    if (Module["cwPool"]) Module["cwPool"].resize($0);
  },
  18419: () => {
    const data = Module["cwInput"];
    Module["cwInput"] = null;
    return Module["cwWeb"].store(data);
  },
  18517: ($0, $1) => {
    Module["cwResult"] = GROWABLE_HEAP_U8().slice($0, $0 + $1);
  },
  18569: $0 => {
    if (!Module["cwProgress"]) return 0;
    Module["cwProgress"]($0);
    return 1;
  },
  18646: () => (Module["candleArgs"] || []).length,
  18694: $0 => Module["cwWeb"].string($0 ? Module["candleArgs"][$0 - 1] : "candle"),
  18773: $0 => Module["cwWeb"].get($0).byteLength,
  18820: $0 => {
    Module["cwWeb"].drop($0);
  },
  18850: ($0, $1) => {
    const api = Module["cwWeb"];
    GROWABLE_HEAP_U8().set(api.get($0), $1);
    api.drop($0);
  },
  18926: $0 => {
    Module["cwWeb"].drop($0);
  },
  18956: $0 => {
    Module["cwWeb"].drop($0);
  },
  18986: $0 => {
    const api = Module["cwWeb"];
    const result = api.get($0);
    const body = result.body;
    result.body = null;
    return api.store(body);
  }
};
function web_init() {
  if (Module["cwWeb"]) return;
  const decoder = new TextDecoder("utf-8", {
    ignoreBOM: true
  });
  const encoder = new TextEncoder;
  const refs = new Map;
  const jobs = new Map;
  let serial = 0;
  function next() {
    do {
      serial = serial === 2147483647 ? 1 : serial + 1;
    } while (refs.has(serial) || jobs.has(serial));
    return serial;
  }
  function string(s) {
    if (s == null) return 0;
    const bytes = encoder.encode(String(s));
    const p = _cweb_string_buffer(bytes.length);
    if (!p) throw new Error("Browser text exceeds available memory");
    GROWABLE_HEAP_U8().set(bytes, p + 4);
    return p;
  }
  function cancel(id) {
    const job = jobs.get(id);
    if (!job) return false;
    jobs.delete(id);
    try {
      job.cleanup();
    } finally {
      _cweb_release_callback(job.handler);
    }
    return true;
  }
  Module["cwWeb"] = {
    text(p, len) {
      return len ? decoder.decode(GROWABLE_HEAP_U8().slice(p, p + len)) : "";
    },
    string: string,
    store(value) {
      if (value == null) return 0;
      const id = next();
      refs.set(id, value);
      return id;
    },
    get(id) {
      if (!refs.has(id)) throw new Error("Invalid browser handle");
      return refs.get(id);
    },
    context(id) {
      const element = this.get(id);
      if (typeof element.getContext !== "function") throw new Error("Expected an HTML canvas element for Canvas2D");
      const ctx = element.getContext("2d");
      if (!ctx) throw new Error("Canvas 2D context unavailable");
      return ctx;
    },
    drop(id) {
      const value = refs.get(id);
      refs.delete(id);
      if (value && value.disposeCandleResource instanceof Function) queueMicrotask(() => value.disposeCandleResource());
    },
    snapshot(p, n) {
      return GROWABLE_HEAP_U8().slice(p, p + n);
    },
    completeBytes(future, owner, promise) {
      Promise.resolve(promise).then(bytes => {
        if (bytes && bytes.byteLength > 536870912) throw new RangeError("Byte buffer exceeds 512 MiB");
        return this.store(bytes);
      }).then(id => _cweb_settle_bytes(future, owner, id, 0), err => {
        let message = 0;
        try {
          message = string(err && err.message || String(err));
        } catch (_) {}
        _cweb_settle_bytes(future, owner, -1, message);
      });
    },
    guard(fn) {
      try {
        return fn();
      } catch (error) {
        let message = 0;
        try {
          message = string(error && error.message || String(error));
        } catch (_) {}
        _cweb_browser_error(message);
        return 0;
      }
    },
    register(handler, cleanup, element) {
      const id = next();
      jobs.set(id, {
        handler: handler,
        cleanup: cleanup,
        element: element
      });
      return id;
    },
    active(id) {
      return jobs.has(id);
    },
    cancel: cancel,
    prune(parent, includeSelf) {
      for (const [id, job] of jobs) {
        if (job.element && (includeSelf || parent !== job.element) && parent.contains(job.element)) cancel(id);
      }
    }
  };
}
function web_element(op, name, len) {
  const api = Module["cwWeb"];
  return api.guard(() => {
    const key = api.text(name, len);
    switch (op) {
     case 0:
      if (!document.body) throw new Error("No document body. Start Candle after the page body is loaded.");
      return api.store(document.body);
     case 1:
      return api.store(document.createElement(key));
     case 2:
      return api.store(document.getElementById(key));
     case 3:
      return api.store(document.querySelector(key));
     default:
      throw new Error("Unknown element operation");
    }
  });
}
function web_dom_read(id, op, p, len) {
  const api = Module["cwWeb"];
  return api.guard(() => {
    if (op === 4) return api.string(document.title);
    const el = api.get(id);
    const name = api.text(p, len);
    switch (op) {
     case 0:
      return api.string(el.textContent || "");
     case 1:
      return api.string(el.value || "");
     case 2:
      return api.string(el.getAttribute(name) || "");
     case 3:
      return api.string(el.style.getPropertyValue(name));
     default:
      throw new Error("Unknown DOM read");
    }
  });
}
function web_dom_write(id, op, k, kn, v, vn) {
  const api = Module["cwWeb"];
  api.guard(() => {
    const key = api.text(k, kn), value = api.text(v, vn);
    if (op === 7) {
      document.title = value;
      return;
    }
    const el = api.get(id);
    switch (op) {
     case 0:
      api.prune(el, false);
      el.textContent = value;
      break;
     case 1:
      el.value = value;
      break;
     case 2:
      el.setAttribute(key, value);
      break;
     case 3:
      el.removeAttribute(key);
      break;
     case 4:
      el.style.setProperty(key, value);
      break;
     case 5:
      el.classList.add(key);
      break;
     case 6:
      el.classList.remove(key);
      break;
     default:
      throw new Error("Unknown DOM write");
    }
  });
}
function web_tree(id, op, child) {
  const api = Module["cwWeb"];
  api.guard(() => {
    const el = api.get(id);
    switch (op) {
     case 0:
      el.appendChild(api.get(child));
      break;
     case 1:
      api.prune(el, true);
      el.remove();
      break;
     case 2:
      api.prune(el, false);
      el.replaceChildren();
      break;
     case 3:
      el.focus();
      break;
     case 4:
      el.click();
      break;
     default:
      throw new Error("Unknown DOM tree operation");
    }
  });
}
function web_listen(el, p, len, once, handler) {
  const api = Module["cwWeb"];
  return api.guard(() => {
    const node = api.get(el), name = api.text(p, len);
    let id;
    function listener(ev) {
      if (!api.active(id)) return;
      const target = ev.target || {};
      const snapshot = {
        strings: [ ev.type, target.value || "", ev.key || "", target.id || "" ],
        coords: [ ev.clientX || 0, ev.clientY || 0, ev.offsetX || 0, ev.offsetY || 0, ev.button || 0 ],
        ev: ev
      };
      try {
        _cweb_dispatch(handler, 0, api.store(snapshot), 0);
      } finally {
        snapshot.ev = null;
        if (once) api.cancel(id);
      }
    }
    node.addEventListener(name, listener, {
      once: !!once
    });
    id = api.register(handler, () => node.removeEventListener(name, listener), node);
    return id;
  });
}
function web_event_text(id, field) {
  const api = Module["cwWeb"];
  return api.guard(() => api.string(api.get(id).strings[field] || ""));
}
function web_event_number(id, field) {
  const api = Module["cwWeb"];
  return api.guard(() => api.get(id).coords[field] || 0);
}
function web_event_action(id, stop) {
  const api = Module["cwWeb"];
  api.guard(() => {
    const ev = api.get(id).ev;
    if (!ev) throw new Error("The event dispatch has finished");
    if (stop) ev.stopPropagation(); else ev.preventDefault();
  });
}
function web_subscription(id, cancel) {
  const api = Module["cwWeb"];
  return api.guard(() => cancel ? api.cancel(id) : api.active(id));
}
function web_timer(ms, repeat, frame, handler) {
  const api = Module["cwWeb"];
  return api.guard(() => {
    let id;
    function fire(time) {
      if (!api.active(id)) return;
      try {
        _cweb_dispatch(handler, frame ? 2 : 1, 0, time || 0);
      } finally {
        if (!repeat) api.cancel(id);
      }
    }
    const timer = frame ? requestAnimationFrame(fire) : repeat ? setInterval(fire, ms) : setTimeout(fire, ms);
    id = api.register(handler, () => {
      if (frame) cancelAnimationFrame(timer); else if (repeat) clearInterval(timer); else clearTimeout(timer);
    });
    return id;
  });
}
function web_storage_get(session, k, n) {
  const api = Module["cwWeb"];
  return api.guard(() => api.string((session ? sessionStorage : localStorage).getItem(api.text(k, n))));
}
function web_storage_write(session, op, k, kn, v, vn) {
  const api = Module["cwWeb"];
  api.guard(() => {
    const storage = session ? sessionStorage : localStorage;
    const key = api.text(k, kn);
    switch (op) {
     case 0:
      storage.setItem(key, api.text(v, vn));
      break;
     case 1:
      storage.removeItem(key);
      break;
     case 2:
      storage.clear();
      break;
     default:
      throw new Error("Unknown storage operation");
    }
  });
}
function web_location(field, p, n) {
  const api = Module["cwWeb"];
  return api.guard(() => {
    if (field === 0) return api.string(location.href);
    if (field === 1) return api.string(location.origin);
    return api.string(new URLSearchParams(location.search).get(api.text(p, n)));
  });
}
function web_draw(id, op, x, y, w, h, extra, p, n) {
  const api = Module["cwWeb"];
  api.guard(() => {
    const ctx = api.context(id);
    const text = api.text(p, n);
    switch (op) {
     case 0:
      break;
     case 1:
      ctx.fillStyle = text;
      break;
     case 2:
      ctx.strokeStyle = text;
      break;
     case 3:
      ctx.lineWidth = x;
      break;
     case 4:
      ctx.font = text;
      break;
     case 5:
      ctx.textAlign = text;
      break;
     case 6:
      ctx.clearRect(x, y, w, h);
      break;
     case 7:
      ctx.fillRect(x, y, w, h);
      break;
     case 8:
      ctx.strokeRect(x, y, w, h);
      break;
     case 9:
      ctx.fillText(text, x, y);
      break;
     case 10:
      ctx.strokeText(text, x, y);
      break;
     case 11:
      ctx.beginPath();
      break;
     case 12:
      ctx.closePath();
      break;
     case 13:
      ctx.moveTo(x, y);
      break;
     case 14:
      ctx.lineTo(x, y);
      break;
     case 15:
      ctx.arc(x, y, w, h, extra, false);
      break;
     case 16:
      ctx.arc(x, y, w, h, extra, true);
      break;
     case 17:
      ctx.fill();
      break;
     case 18:
      ctx.stroke();
      break;
     case 19:
      ctx.save();
      break;
     case 20:
      ctx.restore();
      break;
     case 21:
      ctx.translate(x, y);
      break;
     case 22:
      ctx.scale(x, y);
      break;
     case 23:
      ctx.rotate(x);
      break;
     case 24:
      ctx.resetTransform();
      break;
     case 25:
      ctx.globalAlpha = x;
      break;
     case 26:
      ctx.quadraticCurveTo(x, y, w, h);
      break;
     case 27:
      ctx.lineCap = text;
      break;
     case 28:
      ctx.lineJoin = text;
      break;
     default:
      throw new Error("Unknown Canvas 2D operation");
    }
  });
}
function web_measure(id, text, len) {
  const api = Module["cwWeb"];
  return api.guard(() => id ? api.context(id).measureText(api.text(text, len)).width : globalThis.devicePixelRatio || 1);
}
function web_headers() {
  const api = Module["cwWeb"];
  return api.guard(() => api.store(new Headers));
}
function web_header_set(id, k, kn, v, vn) {
  const api = Module["cwWeb"];
  api.guard(() => api.get(id).set(api.text(k, kn), api.text(v, vn)));
}
function web_fetch_js(m, mn, u, un, b, bn, c, cn, headers, ms, destination, callback, binary, stream) {
  const api = Module["cwWeb"];
  const method = api.text(m, mn).toUpperCase(), url = api.text(u, un);
  const contentType = api.text(c, cn), controller = new AbortController;
  let timer = 0, expired = false;
  const id = callback ? api.register(destination, () => {
    if (timer) clearTimeout(timer);
    controller.abort();
  }) : 0;
  async function request() {
    try {
      const outgoing = new Headers(headers ? api.get(headers) : undefined);
      if (contentType && !outgoing.has("Content-Type")) outgoing.set("Content-Type", contentType);
      const options = {
        method: method,
        headers: outgoing,
        signal: controller.signal
      };
      if (method !== "GET" && method !== "HEAD" && b) options.body = binary ? api.snapshot(b, bn) : api.text(b, bn);
      if (ms) timer = setTimeout(() => {
        expired = true;
        controller.abort();
      }, ms);
      const response = await fetch(url, options);
      const result = {
        status: response.status,
        url: response.url,
        headers: new Headers(response.headers),
        statusText: response.statusText,
        error: ""
      };
      if (stream) {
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
        if (bytes.byteLength > 536870912) throw new RangeError("Response exceeds 512 MiB. Use Fetch.open().");
        result.body = new Uint8Array(bytes);
      }
      return result;
    } catch (err) {
      const error = expired ? "Fetch timeout" : String(err && err.message || err);
      return {
        status: 0,
        url: url,
        statusText: "",
        body: new Uint8Array,
        headers: null,
        error: error
      };
    } finally {
      if (timer) clearTimeout(timer);
    }
  }
  request().then(result => {
    if (!callback) {
      _cweb_resolve_response(destination, api.store(result));
    } else if (api.active(id)) {
      try {
        _cweb_dispatch(destination, 3, api.store(result), 0);
      } finally {
        api.cancel(id);
      }
    }
  });
  return id;
}
function web_stream_read(future, owner, id, ms) {
  const api = Module["cwWeb"];
  async function read() {
    const state = api.get(id);
    if (state.busy) throw new Error("Only one Fetch read may be pending");
    const reader = state.reader;
    if (!reader) return null;
    state.busy = true;
    let expired = false;
    const timer = ms ? setTimeout(() => {
      expired = true;
      state.cancel();
    }, ms) : 0;
    try {
      const chunk = await reader.read();
      if (expired) throw new Error("Fetch read timeout");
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
}
function web_response_status(id) {
  const api = Module["cwWeb"];
  return api.guard(() => api.get(id).status);
}
function web_response_text(id, field, p, n) {
  const api = Module["cwWeb"];
  return api.guard(() => {
    const response = api.get(id);
    switch (field) {
     case 1:
      return api.string(response.url);
     case 2:
      return api.string(response.statusText);
     case 3:
      return api.string(response.error);
     case 4:
      return api.string(response.headers && response.headers.get(api.text(p, n)) || "");
     default:
      throw new Error("Unknown Fetch response field");
    }
  });
}
function web_invoke_js(destination, n, nn, p, pn) {
  const api = Module["cwWeb"];
  const name = api.text(n, nn), input = api.text(p, pn);
  Promise.resolve().then(() => window["Candle"]["invoke"](name, input)).then(value => {
    if (typeof value !== "string") throw new TypeError("Candle host function must return a string");
    return api.string(value);
  }).then(result => _cweb_settle_call(destination, result, 0), error => {
    let message = 0;
    try {
      message = api.string(String(error && error.message || error));
    } catch (_) {}
    _cweb_settle_call(destination, message, 1);
  });
}
function web_has_opfs() {
  return !!(globalThis.navigator && navigator.storage && navigator.storage.getDirectory);
}
function web_file(future, op, p, n, b, bn, node, index) {
  const api = Module["cwWeb"];
  async function read(file) {
    if (file.size > 536870912) throw new RangeError("File exceeds 512 MiB");
    return new Uint8Array(await file.arrayBuffer());
  }
  async function perform() {
    if (op === 4) {
      const files = api.get(node).files;
      if (!files || !files[index]) throw new Error("No file selected at the specified index");
      return await read(files[index]);
    }
    const parts = api.text(p, n).split("/");
    if (parts.some(s => !s || s === "." || s === ".." || s.includes(String.fromCharCode(92)) || s.includes(String.fromCharCode(0)))) throw new Error("Use a relative OPFS path with nonempty names and no dot segments");
    const name = parts.pop();
    if (!navigator.storage || !navigator.storage.getDirectory) throw new Error("Origin private file storage is unavailable for this page");
    const data = op === 1 ? api.snapshot(b, bn) : null;
    try {
      let dir = await navigator.storage.getDirectory();
      for (const part of parts) dir = await dir.getDirectoryHandle(part, {
        create: op === 1
      });
      const file = await dir.getFileHandle(name, {
        create: op === 1
      });
      if (op === 0) return await read(await file.getFile());
      if (op === 1) {
        const writer = await file.createWritable();
        try {
          await writer.write(data);
          await writer.close();
        } catch (e) {
          try {
            await writer.abort();
          } catch (_) {}
          throw e;
        }
      } else if (op === 3) {
        await dir.removeEntry(name);
      } else if (op !== 2) throw new Error("Unknown OPFS operation");
      return new Uint8Array;
    } catch (err) {
      if ((op === 2 || op === 3) && err.name === "NotFoundError") return null;
      throw err;
    }
  }
  api.completeBytes(future, 0, perform());
}
function web_file_name(id, index) {
  const api = Module["cwWeb"];
  return api.guard(() => {
    const files = api.get(id).files;
    if (!files) throw new Error("Expected an input of type file");
    return files[index] ? api.string(files[index].name) : 0;
  });
}
function web_download(p, n, t, tn, b, bn) {
  const api = Module["cwWeb"];
  api.guard(() => {
    const link = document.createElement("a");
    const blob = new Blob([ api.snapshot(b, bn) ], {
      type: api.text(t, tn)
    });
    link.download = api.text(p, n);
    const url = URL.createObjectURL(blob);
    try {
      link.href = url;
      document.body.appendChild(link);
      link.click();
    } finally {
      link.remove();
      setTimeout(() => URL.revokeObjectURL(url), 1e3);
    }
  });
}
function web_socket(p, n, proto, pn) {
  const api = Module["cwWeb"];
  return api.guard(() => {
    const url = api.text(p, n), protocol = api.text(proto, pn);
    const ws = protocol ? new WebSocket(url, protocol) : new WebSocket(url);
    ws.binaryType = "arraybuffer";
    const state = {
      ws: ws,
      listeners: new Set,
      code: 0,
      reason: "",
      dropped: false,
      disposeCandleResource() {
        this.dropped = true;
        if (!this.listeners.size && ws.readyState < 2) ws.close();
      }
    };
    ws.addEventListener("close", event => {
      state.code = event.code;
      state.reason = event.reason;
      setTimeout(() => {
        for (const id of state.listeners) api.cancel(id);
      }, 0);
    }, {
      once: true
    });
    return api.store(state);
  });
}
function web_socket_listen(socket, kind, handler) {
  const api = Module["cwWeb"];
  return api.guard(() => {
    const state = api.get(socket), ws = state.ws;
    if (ws.readyState === 3) throw new Error("Cannot register a listener on a closed WebSocket");
    const name = [ "open", "message", "message", "error", "close" ][kind];
    let id;
    function listener(event) {
      if (!api.active(id)) return;
      const text = typeof event.data === "string";
      if (kind === 1) {
        if (text) _cweb_dispatch(handler, 4, api.string(event.data), 0);
      } else if (kind === 2) {
        if (!text) {
          if (event.data.byteLength > 536870912) {
            ws.close(4009, "Message exceeds the Candle byte limit");
            return;
          }
          _cweb_dispatch(handler, 5, api.store(new Uint8Array(event.data)), 0);
        }
      } else {
        try {
          _cweb_dispatch(handler, 1, 0, 0);
        } finally {
          if (kind === 0 || kind === 4) api.cancel(id);
        }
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
}
function web_socket_action(socket, code, p, n) {
  const api = Module["cwWeb"];
  api.guard(() => {
    const ws = api.get(socket).ws;
    if (code > 0) {
      ws.close(code, api.text(p, n));
      return;
    }
    if (ws.readyState !== 1) throw new Error("WebSocket is not open");
    ws.send(code ? api.snapshot(p, n) : api.text(p, n));
  });
}
function web_socket_number(id, field) {
  const api = Module["cwWeb"];
  return api.guard(() => {
    const state = api.get(id);
    return field === 0 ? state.ws.readyState : field === 1 ? state.ws.bufferedAmount : state.code;
  });
}
function web_socket_string(id, field) {
  const api = Module["cwWeb"];
  return api.guard(() => {
    const state = api.get(id);
    return api.string(field === 0 ? state.ws.url : field === 1 ? state.ws.protocol : state.reason);
  });
}
function web_compute_start(future, fn, fn_len, args, argc, timeout_ms) {
  const api = Module["cwWeb"];
  const jobs = Module["cwComputeJobs"] || (Module["cwComputeJobs"] = new Map);
  let worker, timer;
  function finish(value, error) {
    if (jobs.get(future) !== cancel) return;
    jobs.delete(future);
    if (timer) clearTimeout(timer);
    if (worker) worker.terminate();
    if (error != null) {
      let message = 0;
      try {
        message = api.string(String(error));
      } catch (_) {}
      _cweb_settle_compute(future, BigInt(0), 1, message);
    } else {
      _cweb_settle_compute(future, value, 0, 0);
    }
  }
  function cancel() {
    finish(null, "Web.compute cancelled");
  }
  jobs.set(future, cancel);
  try {
    const name = api.text(fn, fn_len);
    const names = Module["candleExports"];
    const arities = Module["candleIntArity"];
    if (!Array.isArray(names) || !names.includes(name)) throw new Error("Web.compute requires --export " + name);
    if (!arities || !Object.prototype.hasOwnProperty.call(arities, name)) throw new Error("Web.compute requires int parameters and an int return value");
    if (argc !== arities[name]) throw new Error("Web.compute expected " + arities[name] + " arguments for " + name);
    if (timeout_ms < 0) throw new Error("Invalid Web.compute timeout");
    const script = Module["candleScriptURL"];
    const threads = Module["candleThreads"] || 1;
    const values = new BigInt64Array(GROWABLE_HEAP_U8().buffer, args, argc).slice();
    worker = new Worker(new URL("compute.js", script), {
      name: "candle-compute"
    });
    worker.onmessage = event => {
      const result = event.data;
      if (result && typeof result.value === "bigint") finish(result.value, null); else finish(null, result && result.error || "Invalid Web.compute result");
    };
    worker.onerror = event => {
      event.preventDefault();
      finish(null, event.message || "Unable to start the compute worker");
    };
    worker.onmessageerror = () => finish(null, "Invalid Web.compute message");
    if (timeout_ms) timer = setTimeout(() => finish(null, "Web.compute timeout"), timeout_ms);
    worker.postMessage({
      script: script,
      threads: threads,
      name: name,
      args: values
    }, [ values.buffer ]);
  } catch (error) {
    finish(null, error && error.message || String(error));
  }
}
function web_compute_stop(future) {
  const jobs = Module["cwComputeJobs"];
  const cancel = jobs && jobs.get(future);
  if (!cancel) return 0;
  cancel();
  return 1;
}
function web_submit_packet(future, fn, len, data, size, timeout, priority, progress) {
  const api = Module["cwWeb"];
  let promise;
  try {
    promise = Module["cwPool"].submit(future, api.text(fn, len), api.snapshot(data, size), timeout, priority, value => _cweb_dispatch(progress, 2, 0, value));
  } catch (error) {
    promise = Promise.reject(error);
  }
  api.completeBytes(future, progress, promise);
}
function web_has_feature(p, n) {
  return Module["cwDevices"].has(Module["cwWeb"].text(p, n));
}
function web_request_resource(future, k, kn, p, pn) {
  const api = Module["cwWeb"];
  Module["cwDevices"].request(api.text(k, kn), api.text(p, pn)).then(resource => {
    _cweb_settle_resource(future, api.store(resource), 0);
  }, error => _cweb_settle_resource(future, 0, Module["cwDevices"].failure(error)));
}
function web_device_action(future, owner, id, target, k, kn, p, pn, b, bn, index) {
  const api = Module["cwWeb"];
  const service = Module["cwDevices"];
  service.act(id, target, api.text(k, kn), api.text(p, pn), b, bn, index).then(value => api.string(value)).then(result => _cweb_settle_call(future, result, 0), error => _cweb_settle_call(future, service.failure(error), 1)).finally(() => _cweb_release_callback(owner));
}
function web_device_read(future, owner, id, index, length) {
  Module["cwWeb"].completeBytes(future, owner, Module["cwDevices"].read(id, index, length));
}
function web_device_name(id) {
  const api = Module["cwWeb"];
  return api.guard(() => api.string(api.get(id).label));
}
function web_json_parse(p, n) {
  try {
    const encoder = new TextEncoder;
    const text = new TextDecoder("utf-8", {
      ignoreBOM: true
    }).decode(GROWABLE_HEAP_U8().slice(p, p + n));
    const min = BigInt("-9223372036854775808"), max = BigInt("9223372036854775807");
    function numeric(raw) {
      if (raw.length <= 20 && raw !== "-0" && !/[.eE]/.test(raw)) {
        const exact = BigInt(raw);
        if (exact >= min && exact <= max) return exact;
      }
      const v = Number(raw);
      if (!Number.isFinite(v)) throw Error("number out of range");
      return v;
    }
    let root;
    if (JSON.parse("0", (k, v, ctx) => !!ctx && ctx.source === "0")) {
      root = JSON.parse(text, (k, v, ctx) => typeof v === "number" ? numeric(ctx.source) : v);
    } else {
      JSON.parse(text);
      const numbers = [];
      const pieces = [];
      let last = 0;
      for (let i = 0; i < text.length; ) {
        if (text.charCodeAt(i) === 34) {
          ++i;
          while (i < text.length && text.charCodeAt(i) !== 34) i += text.charCodeAt(i) === 92 ? 2 : 1;
          ++i;
        } else if (text[i] === "-" || (text[i] >= "0" && text[i] <= "9")) {
          const begin = i++;
          while (i < text.length && /[0-9.eE+-]/.test(text[i])) ++i;
          pieces.push(text.slice(last, begin), String(numbers.push(text.slice(begin, i)) - 1));
          last = i;
        } else ++i;
      }
      pieces.push(text.slice(last));
      const indexed = pieces.join("");
      root = JSON.parse(indexed, (k, v) => typeof v === "number" ? numeric(numbers[v]) : v);
    }
    const nodes = [], edges = [], rendered = [], values = [];
    let length = 0, bytes = 0;
    function save(token) {
      if (token.isWellFormed) {
        if (!token.isWellFormed()) throw Error("invalid Unicode");
      } else {
        for (const ch of token) {
          const cp = ch.codePointAt(0);
          if (cp >= 55296 && cp <= 57343) throw Error("invalid Unicode");
        }
      }
      const buf = encoder.encode(token);
      const at = bytes;
      bytes += buf.length + 1;
      values.push(buf);
      return [ at, buf.length ];
    }
    function append(token) {
      rendered.push(token);
      length += token.length === 1 && token.charCodeAt(0) < 128 ? 1 : encoder.encode(token).length;
    }
    function build(v, depth) {
      if (depth >= 128) throw Error("maximum JSON depth exceeded");
      const start = length;
      let tag = 0, at = 0, size = 0, first = 0, count = 0;
      if (v !== null && typeof v === "object") {
        const array = Array.isArray(v), children = [];
        const keys = array ? null : Object.keys(v).sort();
        count = array ? v.length : keys.length;
        tag = array ? 5 : 6;
        append(array ? "[" : "{");
        for (let i = 0; i < count; i++) {
          if (i) append(",");
          const key = array ? i : keys[i];
          let pos = 0, len = 0;
          if (!array) {
            [pos, len] = save(key);
            append(JSON.stringify(key));
            append(":");
          }
          children.push(pos, len, build(v[key], depth + 1));
        }
        append(array ? "]" : "}");
        first = edges.length / 3;
        for (const word of children) edges.push(word);
      } else {
        if (v === null) tag = 0; else if (typeof v === "boolean") tag = 1; else if (typeof v === "bigint") tag = 2; else if (typeof v === "number") tag = 3; else tag = 4;
        const value = Object.is(v, -0) ? "-0" : String(v);
        if (tag) [at, size] = save(value);
        append(tag === 4 ? JSON.stringify(v) : value);
      }
      const index = nodes.length / 7;
      nodes.push(tag, start, length, at, size, first, count);
      return index;
    }
    build(root, 0);
    const json = encoder.encode(rendered.join(""));
    const total = 12 + 4 * (nodes.length + edges.length) + json.length + bytes;
    if (total > 2147483647 || json.length !== length) return 0;
    const data = _cw_json_bytes(total);
    if (!data) return 0;
    let i = data >>> 2;
    GROWABLE_HEAP_U32()[i++] = nodes.length / 7;
    GROWABLE_HEAP_U32()[i++] = edges.length / 3;
    GROWABLE_HEAP_U32()[i++] = json.length;
    GROWABLE_HEAP_U32().set(nodes, i);
    i += nodes.length;
    GROWABLE_HEAP_U32().set(edges, i);
    i += edges.length;
    i *= 4;
    GROWABLE_HEAP_U8().set(json, i);
    i += json.length;
    for (const buf of values) {
      GROWABLE_HEAP_U8().set(buf, i);
      i += buf.length;
      GROWABLE_HEAP_U8()[i++] = 0;
    }
    return data;
  } catch (e) {
    return 0;
  }
}
function web_json_quote(p, len) {
  const text = new TextDecoder("utf-8", {
    ignoreBOM: true
  }).decode(GROWABLE_HEAP_U8().slice(p, p + len));
  const bytes = (new TextEncoder).encode(JSON.stringify(text));
  const data = _cw_json_bytes(4 + bytes.length);
  if (!data) return 0;
  GROWABLE_HEAP_U32()[data >>> 2] = bytes.length;
  GROWABLE_HEAP_U8().set(bytes, data + 4);
  return data;
}
function cw_js_requested_threads() {
  const n = Module["candleThreads"];
  if (n == null || !Number.isFinite(Number(n))) return 0;
  return Math.max(1, Math.min(32, Math.floor(Number(n))));
}
/** @constructor */ function ExitStatus(status) {
  this.name = "ExitStatus";
  this.message = `Program terminated with exit(${status})`;
  this.status = status;
}
var terminateWorker = worker => {
  worker.terminate();
  worker.onmessage = e => {};
};
var killThread = pthread_ptr => {
  var worker = PThread.pthreads[pthread_ptr];
  delete PThread.pthreads[pthread_ptr];
  terminateWorker(worker);
  __emscripten_thread_free_data(pthread_ptr);
  PThread.runningWorkers.splice(PThread.runningWorkers.indexOf(worker), 1);
  worker.pthread_ptr = 0;
};
var cancelThread = pthread_ptr => {
  var worker = PThread.pthreads[pthread_ptr];
  worker.postMessage({
    "cmd": "cancel"
  });
};
var cleanupThread = pthread_ptr => {
  var worker = PThread.pthreads[pthread_ptr];
  PThread.returnWorkerToPool(worker);
};
var spawnThread = threadParams => {
  var worker = PThread.getNewWorker();
  if (!worker) {
    return 6;
  }
  PThread.runningWorkers.push(worker);
  PThread.pthreads[threadParams.pthread_ptr] = worker;
  worker.pthread_ptr = threadParams.pthread_ptr;
  var msg = {
    "cmd": "run",
    "start_routine": threadParams.startRoutine,
    "arg": threadParams.arg,
    "pthread_ptr": threadParams.pthread_ptr
  };
  worker.postMessage(msg, threadParams.transferList);
  return 0;
};
var runtimeKeepaliveCounter = 0;
var keepRuntimeAlive = () => noExitRuntime || runtimeKeepaliveCounter > 0;
var stackSave = () => _emscripten_stack_get_current();
var stackRestore = val => __emscripten_stack_restore(val);
var stackAlloc = sz => __emscripten_stack_alloc(sz);
var INT53_MAX = 9007199254740992;
var INT53_MIN = -9007199254740992;
var bigintToI53Checked = num => (num < INT53_MIN || num > INT53_MAX) ? NaN : Number(num);
/** @type{function(number, (number|boolean), ...number)} */ var proxyToMainThread = (funcIndex, emAsmAddr, sync, ...callArgs) => {
  var serializedNumCallArgs = callArgs.length * 2;
  var sp = stackSave();
  var args = stackAlloc(serializedNumCallArgs * 8);
  var b = ((args) >> 3);
  for (var i = 0; i < callArgs.length; i++) {
    var arg = callArgs[i];
    if (typeof arg == "bigint") {
      HEAP64[b + 2 * i] = 1n;
      HEAP64[b + 2 * i + 1] = arg;
    } else {
      HEAP64[b + 2 * i] = 0n;
      GROWABLE_HEAP_F64()[b + 2 * i + 1] = arg;
    }
  }
  var rtn = __emscripten_run_on_main_thread_js(funcIndex, emAsmAddr, serializedNumCallArgs, args, sync);
  stackRestore(sp);
  return rtn;
};
function _proc_exit(code) {
  if (ENVIRONMENT_IS_PTHREAD) return proxyToMainThread(0, 0, 1, code);
  EXITSTATUS = code;
  if (!keepRuntimeAlive()) {
    PThread.terminateAllThreads();
    Module["onExit"]?.(code);
    ABORT = true;
  }
  quit_(code, new ExitStatus(code));
}
var handleException = e => {
  if (e instanceof ExitStatus || e == "unwind") {
    return EXITSTATUS;
  }
  quit_(1, e);
};
function exitOnMainThread(returnCode) {
  if (ENVIRONMENT_IS_PTHREAD) return proxyToMainThread(1, 0, 0, returnCode);
  _exit(returnCode);
}
/** @suppress {duplicate } */ /** @param {boolean|number=} implicit */ var exitJS = (status, implicit) => {
  EXITSTATUS = status;
  if (ENVIRONMENT_IS_PTHREAD) {
    exitOnMainThread(status);
    throw "unwind";
  }
  _proc_exit(status);
};
var _exit = exitJS;
var PThread = {
  unusedWorkers: [],
  runningWorkers: [],
  tlsInitFunctions: [],
  pthreads: {},
  init() {
    if (ENVIRONMENT_IS_PTHREAD) {
      PThread.initWorker();
    } else {
      PThread.initMainThread();
    }
  },
  initMainThread() {
    var pthreadPoolSize = Module["candleThreads"] - 1;
    while (pthreadPoolSize--) {
      PThread.allocateUnusedWorker();
    }
    addOnPreRun(() => {
      addRunDependency("loading-workers");
      PThread.loadWasmModuleToAllWorkers(() => removeRunDependency("loading-workers"));
    });
  },
  initWorker() {
    noExitRuntime = false;
  },
  setExitStatus: status => EXITSTATUS = status,
  terminateAllThreads__deps: [ "$terminateWorker" ],
  terminateAllThreads: () => {
    for (var worker of PThread.runningWorkers) {
      terminateWorker(worker);
    }
    for (var worker of PThread.unusedWorkers) {
      terminateWorker(worker);
    }
    PThread.unusedWorkers = [];
    PThread.runningWorkers = [];
    PThread.pthreads = [];
  },
  returnWorkerToPool: worker => {
    var pthread_ptr = worker.pthread_ptr;
    delete PThread.pthreads[pthread_ptr];
    PThread.unusedWorkers.push(worker);
    PThread.runningWorkers.splice(PThread.runningWorkers.indexOf(worker), 1);
    worker.pthread_ptr = 0;
    __emscripten_thread_free_data(pthread_ptr);
  },
  receiveObjectTransfer(data) {},
  threadInitTLS() {
    PThread.tlsInitFunctions.forEach(f => f());
  },
  loadWasmModuleToWorker: worker => new Promise(onFinishedLoading => {
    worker.onmessage = e => {
      var d = e["data"];
      var cmd = d["cmd"];
      if (d["targetThread"] && d["targetThread"] != _pthread_self()) {
        var targetWorker = PThread.pthreads[d["targetThread"]];
        if (targetWorker) {
          targetWorker.postMessage(d, d["transferList"]);
        } else {
          err(`Internal error! Worker sent a message "${cmd}" to target pthread ${d["targetThread"]}, but that thread no longer exists!`);
        }
        return;
      }
      if (cmd === "checkMailbox") {
        checkMailbox();
      } else if (cmd === "spawnThread") {
        spawnThread(d);
      } else if (cmd === "cleanupThread") {
        cleanupThread(d["thread"]);
      } else if (cmd === "killThread") {
        killThread(d["thread"]);
      } else if (cmd === "cancelThread") {
        cancelThread(d["thread"]);
      } else if (cmd === "loaded") {
        worker.loaded = true;
        onFinishedLoading(worker);
      } else if (cmd === "alert") {
        alert(`Thread ${d["threadId"]}: ${d["text"]}`);
      } else if (d.target === "setimmediate") {
        worker.postMessage(d);
      } else if (cmd === "callHandler") {
        Module[d["handler"]](...d["args"]);
      } else if (cmd) {
        err(`worker sent an unknown command ${cmd}`);
      }
    };
    worker.onerror = e => {
      var message = "worker sent an error!";
      err(`${message} ${e.filename}:${e.lineno}: ${e.message}`);
      throw e;
    };
    var handlers = [];
    var knownHandlers = [ "onExit", "onAbort", "print", "printErr" ];
    for (var handler of knownHandlers) {
      if (Module.propertyIsEnumerable(handler)) {
        handlers.push(handler);
      }
    }
    worker.postMessage({
      "cmd": "load",
      "handlers": handlers,
      "wasmMemory": wasmMemory,
      "wasmModule": wasmModule
    });
  }),
  loadWasmModuleToAllWorkers(onMaybeReady) {
    if (ENVIRONMENT_IS_PTHREAD) {
      return onMaybeReady();
    }
    let pthreadPoolReady = Promise.all(PThread.unusedWorkers.map(PThread.loadWasmModuleToWorker));
    pthreadPoolReady.then(onMaybeReady);
  },
  allocateUnusedWorker() {
    var worker;
    var workerOptions = {
      "name": "em-pthread"
    };
    var pthreadMainJs = _scriptName;
    if (Module["mainScriptUrlOrBlob"]) {
      pthreadMainJs = Module["mainScriptUrlOrBlob"];
      if (typeof pthreadMainJs != "string") {
        pthreadMainJs = URL.createObjectURL(pthreadMainJs);
      }
    }
    worker = new Worker(pthreadMainJs, workerOptions);
    PThread.unusedWorkers.push(worker);
  },
  getNewWorker() {
    if (PThread.unusedWorkers.length == 0) {
      return;
    }
    return PThread.unusedWorkers.pop();
  }
};
var callRuntimeCallbacks = callbacks => {
  while (callbacks.length > 0) {
    callbacks.shift()(Module);
  }
};
var establishStackSpace = () => {
  var pthread_ptr = _pthread_self();
  var stackHigh = GROWABLE_HEAP_U32()[(((pthread_ptr) + (52)) >> 2)];
  var stackSize = GROWABLE_HEAP_U32()[(((pthread_ptr) + (56)) >> 2)];
  var stackLow = stackHigh - stackSize;
  _emscripten_stack_set_limits(stackHigh, stackLow);
  stackRestore(stackHigh);
};
var wasmTableMirror = [];
/** @type {WebAssembly.Table} */ var wasmTable;
var getWasmTableEntry = funcPtr => {
  var func = wasmTableMirror[funcPtr];
  if (!func) {
    if (funcPtr >= wasmTableMirror.length) wasmTableMirror.length = funcPtr + 1;
    wasmTableMirror[funcPtr] = func = wasmTable.get(funcPtr);
  }
  return func;
};
var invokeEntryPoint = (ptr, arg) => {
  runtimeKeepaliveCounter = 0;
  var result = getWasmTableEntry(ptr)(arg);
  function finish(result) {
    if (keepRuntimeAlive()) {
      PThread.setExitStatus(result);
    } else {
      __emscripten_thread_exit(result);
    }
  }
  finish(result);
};
var noExitRuntime = Module["noExitRuntime"] || true;
var registerTLSInit = tlsInitFunc => PThread.tlsInitFunctions.push(tlsInitFunc);
function pthreadCreateProxied(pthread_ptr, attr, startRoutine, arg) {
  if (ENVIRONMENT_IS_PTHREAD) return proxyToMainThread(2, 0, 1, pthread_ptr, attr, startRoutine, arg);
  return ___pthread_create_js(pthread_ptr, attr, startRoutine, arg);
}
var ___pthread_create_js = (pthread_ptr, attr, startRoutine, arg) => {
  if (typeof SharedArrayBuffer == "undefined") {
    err("Current environment does not support SharedArrayBuffer, pthreads are not available!");
    return 6;
  }
  var transferList = [];
  var error = 0;
  if (ENVIRONMENT_IS_PTHREAD && (transferList.length === 0 || error)) {
    return pthreadCreateProxied(pthread_ptr, attr, startRoutine, arg);
  }
  if (error) return error;
  var threadParams = {
    startRoutine: startRoutine,
    pthread_ptr: pthread_ptr,
    arg: arg,
    transferList: transferList
  };
  if (ENVIRONMENT_IS_PTHREAD) {
    threadParams.cmd = "spawnThread";
    postMessage(threadParams, transferList);
    return 0;
  }
  return spawnThread(threadParams);
};
var __abort_js = () => {
  abort("");
};
var nowIsMonotonic = 1;
var __emscripten_get_now_is_monotonic = () => nowIsMonotonic;
var __emscripten_init_main_thread_js = tb => {
  __emscripten_thread_init(tb, /*is_main=*/ !ENVIRONMENT_IS_WORKER, /*is_runtime=*/ 1, /*can_block=*/ !ENVIRONMENT_IS_WEB, /*default_stacksize=*/ 1048576, /*start_profiling=*/ false);
  PThread.threadInitTLS();
};
var maybeExit = () => {
  if (!keepRuntimeAlive()) {
    try {
      if (ENVIRONMENT_IS_PTHREAD) __emscripten_thread_exit(EXITSTATUS); else _exit(EXITSTATUS);
    } catch (e) {
      handleException(e);
    }
  }
};
var callUserCallback = func => {
  if (ABORT) {
    return;
  }
  try {
    func();
    maybeExit();
  } catch (e) {
    handleException(e);
  }
};
var __emscripten_thread_mailbox_await = pthread_ptr => {
  if (typeof Atomics.waitAsync === "function") {
    var wait = Atomics.waitAsync(GROWABLE_HEAP_I32(), ((pthread_ptr) >> 2), pthread_ptr);
    wait.value.then(checkMailbox);
    var waitingAsync = pthread_ptr + 128;
    Atomics.store(GROWABLE_HEAP_I32(), ((waitingAsync) >> 2), 1);
  }
};
var checkMailbox = () => {
  var pthread_ptr = _pthread_self();
  if (pthread_ptr) {
    __emscripten_thread_mailbox_await(pthread_ptr);
    callUserCallback(__emscripten_check_mailbox);
  }
};
var __emscripten_notify_mailbox_postmessage = (targetThreadId, currThreadId, mainThreadId) => {
  if (targetThreadId == currThreadId) {
    setTimeout(checkMailbox);
  } else if (ENVIRONMENT_IS_PTHREAD) {
    postMessage({
      "targetThread": targetThreadId,
      "cmd": "checkMailbox"
    });
  } else {
    var worker = PThread.pthreads[targetThreadId];
    if (!worker) {
      return;
    }
    worker.postMessage({
      "cmd": "checkMailbox"
    });
  }
};
var proxiedJSCallArgs = [];
var __emscripten_receive_on_main_thread_js = (funcIndex, emAsmAddr, callingThread, numCallArgs, args) => {
  numCallArgs /= 2;
  proxiedJSCallArgs.length = numCallArgs;
  var b = ((args) >> 3);
  for (var i = 0; i < numCallArgs; i++) {
    if (HEAP64[b + 2 * i]) {
      proxiedJSCallArgs[i] = HEAP64[b + 2 * i + 1];
    } else {
      proxiedJSCallArgs[i] = GROWABLE_HEAP_F64()[b + 2 * i + 1];
    }
  }
  var func = emAsmAddr ? ASM_CONSTS[emAsmAddr] : proxiedFunctionTable[funcIndex];
  PThread.currentProxiedOperationCallerThread = callingThread;
  var rtn = func(...proxiedJSCallArgs);
  PThread.currentProxiedOperationCallerThread = 0;
  return rtn;
};
var __emscripten_thread_cleanup = thread => {
  if (!ENVIRONMENT_IS_PTHREAD) cleanupThread(thread); else postMessage({
    "cmd": "cleanupThread",
    "thread": thread
  });
};
var __emscripten_thread_set_strongref = thread => {};
var readEmAsmArgsArray = [];
var readEmAsmArgs = (sigPtr, buf) => {
  readEmAsmArgsArray.length = 0;
  var ch;
  while (ch = GROWABLE_HEAP_U8()[sigPtr++]) {
    var wide = (ch != 105);
    wide &= (ch != 112);
    buf += wide && (buf % 8) ? 4 : 0;
    readEmAsmArgsArray.push(// Special case for pointers under wasm64 or CAN_ADDRESS_2GB mode.
    ch == 112 ? GROWABLE_HEAP_U32()[((buf) >> 2)] : ch == 106 ? HEAP64[((buf) >> 3)] : ch == 105 ? GROWABLE_HEAP_I32()[((buf) >> 2)] : GROWABLE_HEAP_F64()[((buf) >> 3)]);
    buf += wide ? 8 : 4;
  }
  return readEmAsmArgsArray;
};
var runMainThreadEmAsm = (emAsmAddr, sigPtr, argbuf, sync) => {
  var args = readEmAsmArgs(sigPtr, argbuf);
  if (ENVIRONMENT_IS_PTHREAD) {
    return proxyToMainThread(0, emAsmAddr, sync, ...args);
  }
  return ASM_CONSTS[emAsmAddr](...args);
};
var _emscripten_asm_const_async_on_main_thread = (emAsmAddr, sigPtr, argbuf) => runMainThreadEmAsm(emAsmAddr, sigPtr, argbuf, 0);
var runEmAsmFunction = (code, sigPtr, argbuf) => {
  var args = readEmAsmArgs(sigPtr, argbuf);
  return ASM_CONSTS[code](...args);
};
var _emscripten_asm_const_int = (code, sigPtr, argbuf) => runEmAsmFunction(code, sigPtr, argbuf);
var warnOnce = text => {
  warnOnce.shown ||= {};
  if (!warnOnce.shown[text]) {
    warnOnce.shown[text] = 1;
    err(text);
  }
};
var _emscripten_check_blocking_allowed = () => {};
var _emscripten_clear_timeout = clearTimeout;
var _emscripten_date_now = () => Date.now();
var runtimeKeepalivePush = () => {
  runtimeKeepaliveCounter += 1;
};
var _emscripten_exit_with_live_runtime = () => {
  runtimeKeepalivePush();
  throw "unwind";
};
var _emscripten_get_now;
_emscripten_get_now = () => performance.timeOrigin + performance.now();
var getHeapMax = () => // Stay one Wasm page short of 4GB: while e.g. Chrome is able to allocate
2147483648;
var growMemory = size => {
  var b = wasmMemory.buffer;
  var pages = (size - b.byteLength + 65535) / 65536;
  try {
    wasmMemory.grow(pages);
    updateMemoryViews();
    return 1;
  } /*success*/ catch (e) {}
};
var _emscripten_resize_heap = requestedSize => {
  var oldSize = GROWABLE_HEAP_U8().length;
  requestedSize >>>= 0;
  if (requestedSize <= oldSize) {
    return false;
  }
  var maxHeapSize = getHeapMax();
  if (requestedSize > maxHeapSize) {
    return false;
  }
  var alignUp = (x, multiple) => x + (multiple - x % multiple) % multiple;
  for (var cutDown = 1; cutDown <= 4; cutDown *= 2) {
    var overGrownHeapSize = oldSize * (1 + .2 / cutDown);
    overGrownHeapSize = Math.min(overGrownHeapSize, requestedSize + 100663296);
    var newSize = Math.min(maxHeapSize, alignUp(Math.max(requestedSize, overGrownHeapSize), 65536));
    var replacement = growMemory(newSize);
    if (replacement) {
      return true;
    }
  }
  return false;
};
var runtimeKeepalivePop = () => {
  runtimeKeepaliveCounter -= 1;
};
/** @param {number=} timeout */ var safeSetTimeout = (func, timeout) => {
  runtimeKeepalivePush();
  return setTimeout(() => {
    runtimeKeepalivePop();
    callUserCallback(func);
  }, timeout);
};
var _emscripten_set_timeout = (cb, msecs, userData) => safeSetTimeout(() => getWasmTableEntry(cb)(userData), msecs);
function _fd_close(fd) {
  if (ENVIRONMENT_IS_PTHREAD) return proxyToMainThread(3, 0, 1, fd);
  return 52;
}
function _fd_seek(fd, offset, whence, newOffset) {
  if (ENVIRONMENT_IS_PTHREAD) return proxyToMainThread(4, 0, 1, fd, offset, whence, newOffset);
  offset = bigintToI53Checked(offset);
  return 70;
}
var printCharBuffers = [ null, [], [] ];
var UTF8Decoder = typeof TextDecoder != "undefined" ? new TextDecoder : undefined;
/**
     * Given a pointer 'idx' to a null-terminated UTF8-encoded string in the given
     * array that contains uint8 values, returns a copy of that string as a
     * Javascript String object.
     * heapOrArray is either a regular array, or a JavaScript typed array view.
     * @param {number} idx
     * @param {number=} maxBytesToRead
     * @return {string}
     */ var UTF8ArrayToString = (heapOrArray, idx, maxBytesToRead) => {
  var endIdx = idx + maxBytesToRead;
  var endPtr = idx;
  while (heapOrArray[endPtr] && !(endPtr >= endIdx)) ++endPtr;
  if (endPtr - idx > 16 && heapOrArray.buffer && UTF8Decoder) {
    return UTF8Decoder.decode(heapOrArray.buffer instanceof SharedArrayBuffer ? heapOrArray.slice(idx, endPtr) : heapOrArray.subarray(idx, endPtr));
  }
  var str = "";
  while (idx < endPtr) {
    var u0 = heapOrArray[idx++];
    if (!(u0 & 128)) {
      str += String.fromCharCode(u0);
      continue;
    }
    var u1 = heapOrArray[idx++] & 63;
    if ((u0 & 224) == 192) {
      str += String.fromCharCode(((u0 & 31) << 6) | u1);
      continue;
    }
    var u2 = heapOrArray[idx++] & 63;
    if ((u0 & 240) == 224) {
      u0 = ((u0 & 15) << 12) | (u1 << 6) | u2;
    } else {
      u0 = ((u0 & 7) << 18) | (u1 << 12) | (u2 << 6) | (heapOrArray[idx++] & 63);
    }
    if (u0 < 65536) {
      str += String.fromCharCode(u0);
    } else {
      var ch = u0 - 65536;
      str += String.fromCharCode(55296 | (ch >> 10), 56320 | (ch & 1023));
    }
  }
  return str;
};
var printChar = (stream, curr) => {
  var buffer = printCharBuffers[stream];
  if (curr === 0 || curr === 10) {
    (stream === 1 ? out : err)(UTF8ArrayToString(buffer, 0));
    buffer.length = 0;
  } else {
    buffer.push(curr);
  }
};
/**
     * Given a pointer 'ptr' to a null-terminated UTF8-encoded string in the
     * emscripten HEAP, returns a copy of that string as a Javascript String object.
     *
     * @param {number} ptr
     * @param {number=} maxBytesToRead - An optional length that specifies the
     *   maximum number of bytes to read. You can omit this parameter to scan the
     *   string until the first 0 byte. If maxBytesToRead is passed, and the string
     *   at [ptr, ptr+maxBytesToReadr[ contains a null byte in the middle, then the
     *   string will cut short at that byte index (i.e. maxBytesToRead will not
     *   produce a string of exact length [ptr, ptr+maxBytesToRead[) N.B. mixing
     *   frequent uses of UTF8ToString() with and without maxBytesToRead may throw
     *   JS JIT optimizations off, so it is worth to consider consistently using one
     * @return {string}
     */ var UTF8ToString = (ptr, maxBytesToRead) => ptr ? UTF8ArrayToString(GROWABLE_HEAP_U8(), ptr, maxBytesToRead) : "";
function _fd_write(fd, iov, iovcnt, pnum) {
  if (ENVIRONMENT_IS_PTHREAD) return proxyToMainThread(5, 0, 1, fd, iov, iovcnt, pnum);
  var num = 0;
  for (var i = 0; i < iovcnt; i++) {
    var ptr = GROWABLE_HEAP_U32()[((iov) >> 2)];
    var len = GROWABLE_HEAP_U32()[(((iov) + (4)) >> 2)];
    iov += 8;
    for (var j = 0; j < len; j++) {
      printChar(fd, GROWABLE_HEAP_U8()[ptr + j]);
    }
    num += len;
  }
  GROWABLE_HEAP_U32()[((pnum) >> 2)] = num;
  return 0;
}
PThread.init();
var proxiedFunctionTable = [ _proc_exit, exitOnMainThread, pthreadCreateProxied, _fd_close, _fd_seek, _fd_write ];
var wasmImports;
function assignWasmImports() {
  wasmImports = {
    /** @export */ __pthread_create_js: ___pthread_create_js,
    /** @export */ _abort_js: __abort_js,
    /** @export */ _emscripten_get_now_is_monotonic: __emscripten_get_now_is_monotonic,
    /** @export */ _emscripten_init_main_thread_js: __emscripten_init_main_thread_js,
    /** @export */ _emscripten_notify_mailbox_postmessage: __emscripten_notify_mailbox_postmessage,
    /** @export */ _emscripten_receive_on_main_thread_js: __emscripten_receive_on_main_thread_js,
    /** @export */ _emscripten_thread_cleanup: __emscripten_thread_cleanup,
    /** @export */ _emscripten_thread_mailbox_await: __emscripten_thread_mailbox_await,
    /** @export */ _emscripten_thread_set_strongref: __emscripten_thread_set_strongref,
    /** @export */ cw_js_requested_threads: cw_js_requested_threads,
    /** @export */ emscripten_asm_const_async_on_main_thread: _emscripten_asm_const_async_on_main_thread,
    /** @export */ emscripten_asm_const_int: _emscripten_asm_const_int,
    /** @export */ emscripten_check_blocking_allowed: _emscripten_check_blocking_allowed,
    /** @export */ emscripten_clear_timeout: _emscripten_clear_timeout,
    /** @export */ emscripten_date_now: _emscripten_date_now,
    /** @export */ emscripten_exit_with_live_runtime: _emscripten_exit_with_live_runtime,
    /** @export */ emscripten_get_now: _emscripten_get_now,
    /** @export */ emscripten_resize_heap: _emscripten_resize_heap,
    /** @export */ emscripten_set_timeout: _emscripten_set_timeout,
    /** @export */ exit: _exit,
    /** @export */ fd_close: _fd_close,
    /** @export */ fd_seek: _fd_seek,
    /** @export */ fd_write: _fd_write,
    /** @export */ memory: wasmMemory,
    /** @export */ web_compute_start: web_compute_start,
    /** @export */ web_compute_stop: web_compute_stop,
    /** @export */ web_device_action: web_device_action,
    /** @export */ web_device_name: web_device_name,
    /** @export */ web_device_read: web_device_read,
    /** @export */ web_dom_read: web_dom_read,
    /** @export */ web_dom_write: web_dom_write,
    /** @export */ web_download: web_download,
    /** @export */ web_draw: web_draw,
    /** @export */ web_element: web_element,
    /** @export */ web_event_action: web_event_action,
    /** @export */ web_event_number: web_event_number,
    /** @export */ web_event_text: web_event_text,
    /** @export */ web_fetch_js: web_fetch_js,
    /** @export */ web_file: web_file,
    /** @export */ web_file_name: web_file_name,
    /** @export */ web_has_feature: web_has_feature,
    /** @export */ web_has_opfs: web_has_opfs,
    /** @export */ web_header_set: web_header_set,
    /** @export */ web_headers: web_headers,
    /** @export */ web_init: web_init,
    /** @export */ web_invoke_js: web_invoke_js,
    /** @export */ web_json_parse: web_json_parse,
    /** @export */ web_json_quote: web_json_quote,
    /** @export */ web_listen: web_listen,
    /** @export */ web_location: web_location,
    /** @export */ web_measure: web_measure,
    /** @export */ web_request_resource: web_request_resource,
    /** @export */ web_response_status: web_response_status,
    /** @export */ web_response_text: web_response_text,
    /** @export */ web_socket: web_socket,
    /** @export */ web_socket_action: web_socket_action,
    /** @export */ web_socket_listen: web_socket_listen,
    /** @export */ web_socket_number: web_socket_number,
    /** @export */ web_socket_string: web_socket_string,
    /** @export */ web_storage_get: web_storage_get,
    /** @export */ web_storage_write: web_storage_write,
    /** @export */ web_stream_read: web_stream_read,
    /** @export */ web_submit_packet: web_submit_packet,
    /** @export */ web_subscription: web_subscription,
    /** @export */ web_timer: web_timer,
    /** @export */ web_tree: web_tree
  };
}
var wasmExports = createWasm();
var ___wasm_call_ctors = () => (___wasm_call_ctors = wasmExports["__wasm_call_ctors"])();
var _cweb_string_buffer = Module["_cweb_string_buffer"] = a0 => (_cweb_string_buffer = Module["_cweb_string_buffer"] = wasmExports["cweb_string_buffer"])(a0);
var _cweb_browser_error = Module["_cweb_browser_error"] = a0 => (_cweb_browser_error = Module["_cweb_browser_error"] = wasmExports["cweb_browser_error"])(a0);
var _cweb_release_callback = Module["_cweb_release_callback"] = a0 => (_cweb_release_callback = Module["_cweb_release_callback"] = wasmExports["cweb_release_callback"])(a0);
var _cweb_settle_bytes = Module["_cweb_settle_bytes"] = (a0, a1, a2, a3) => (_cweb_settle_bytes = Module["_cweb_settle_bytes"] = wasmExports["cweb_settle_bytes"])(a0, a1, a2, a3);
var _cweb_dispatch = Module["_cweb_dispatch"] = (a0, a1, a2, a3) => (_cweb_dispatch = Module["_cweb_dispatch"] = wasmExports["cweb_dispatch"])(a0, a1, a2, a3);
var _cweb_resolve_response = Module["_cweb_resolve_response"] = (a0, a1) => (_cweb_resolve_response = Module["_cweb_resolve_response"] = wasmExports["cweb_resolve_response"])(a0, a1);
var _cweb_settle_call = Module["_cweb_settle_call"] = (a0, a1, a2) => (_cweb_settle_call = Module["_cweb_settle_call"] = wasmExports["cweb_settle_call"])(a0, a1, a2);
var _cweb_settle_compute = Module["_cweb_settle_compute"] = (a0, a1, a2, a3) => (_cweb_settle_compute = Module["_cweb_settle_compute"] = wasmExports["cweb_settle_compute"])(a0, a1, a2, a3);
var _cweb_settle_resource = Module["_cweb_settle_resource"] = (a0, a1, a2) => (_cweb_settle_resource = Module["_cweb_settle_resource"] = wasmExports["cweb_settle_resource"])(a0, a1, a2);
var _cw_json_bytes = Module["_cw_json_bytes"] = a0 => (_cw_json_bytes = Module["_cw_json_bytes"] = wasmExports["cw_json_bytes"])(a0);
var _candle_web_thread_limit = Module["_candle_web_thread_limit"] = () => (_candle_web_thread_limit = Module["_candle_web_thread_limit"] = wasmExports["candle_web_thread_limit"])();
var _candle_web_worker_count = Module["_candle_web_worker_count"] = () => (_candle_web_worker_count = Module["_candle_web_worker_count"] = wasmExports["candle_web_worker_count"])();
var _candle_web_worker_jobs = Module["_candle_web_worker_jobs"] = () => (_candle_web_worker_jobs = Module["_candle_web_worker_jobs"] = wasmExports["candle_web_worker_jobs"])();
var __emscripten_tls_init = () => (__emscripten_tls_init = wasmExports["_emscripten_tls_init"])();
var _pthread_self = () => (_pthread_self = wasmExports["pthread_self"])();
var __emscripten_thread_init = (a0, a1, a2, a3, a4, a5) => (__emscripten_thread_init = wasmExports["_emscripten_thread_init"])(a0, a1, a2, a3, a4, a5);
var __emscripten_thread_crashed = () => (__emscripten_thread_crashed = wasmExports["_emscripten_thread_crashed"])();
var _emscripten_main_thread_process_queued_calls = () => (_emscripten_main_thread_process_queued_calls = wasmExports["emscripten_main_thread_process_queued_calls"])();
var _emscripten_main_runtime_thread_id = () => (_emscripten_main_runtime_thread_id = wasmExports["emscripten_main_runtime_thread_id"])();
var __emscripten_run_on_main_thread_js = (a0, a1, a2, a3, a4) => (__emscripten_run_on_main_thread_js = wasmExports["_emscripten_run_on_main_thread_js"])(a0, a1, a2, a3, a4);
var __emscripten_thread_free_data = a0 => (__emscripten_thread_free_data = wasmExports["_emscripten_thread_free_data"])(a0);
var __emscripten_thread_exit = a0 => (__emscripten_thread_exit = wasmExports["_emscripten_thread_exit"])(a0);
var __emscripten_check_mailbox = () => (__emscripten_check_mailbox = wasmExports["_emscripten_check_mailbox"])();
var _emscripten_stack_set_limits = (a0, a1) => (_emscripten_stack_set_limits = wasmExports["emscripten_stack_set_limits"])(a0, a1);
var __emscripten_stack_restore = a0 => (__emscripten_stack_restore = wasmExports["_emscripten_stack_restore"])(a0);
var __emscripten_stack_alloc = a0 => (__emscripten_stack_alloc = wasmExports["_emscripten_stack_alloc"])(a0);
var _emscripten_stack_get_current = () => (_emscripten_stack_get_current = wasmExports["emscripten_stack_get_current"])();
var ___stack_pointer = Module["___stack_pointer"] = 4243728;
var calledRun;
dependenciesFulfilled = function runCaller() {
  if (!calledRun) run();
  if (!calledRun) dependenciesFulfilled = runCaller;
};
function run() {
  if (runDependencies > 0) {
    return;
  }
  if (ENVIRONMENT_IS_PTHREAD) {
    initRuntime();
    startWorker(Module);
    return;
  }
  preRun();
  if (runDependencies > 0) {
    return;
  }
  function doRun() {
    if (calledRun) return;
    calledRun = true;
    Module["calledRun"] = true;
    if (ABORT) return;
    initRuntime();
    Module["onRuntimeInitialized"]?.();
    postRun();
  }
  if (Module["setStatus"]) {
    Module["setStatus"]("Running...");
    setTimeout(function() {
      setTimeout(function() {
        Module["setStatus"]("");
      }, 1);
      doRun();
    }, 1);
  } else {
    doRun();
  }
}
if (Module["preInit"]) {
  if (typeof Module["preInit"] == "function") Module["preInit"] = [ Module["preInit"] ];
  while (Module["preInit"].length > 0) {
    Module["preInit"].pop()();
  }
}
run();
