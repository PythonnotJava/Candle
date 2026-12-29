// Capability detection is passive. Only explicit actions use privileged APIs.
// Called from the page realm, never from the Wasm pthread pool.
Module.cwDevices = (() => {
  const nav = navigator;
  function has(name) {
    try {
      switch (name) {
        case "secureContext": return window.isSecureContext === true;
        case "worker": return typeof Worker === "function";
        case "sharedMemory": return !!window.crossOriginIsolated && typeof SharedArrayBuffer === "function";
        case "permissions": return !!nav.permissions?.query;
        case "opfs": return !!nav.storage?.getDirectory;
        case "filePicker": return typeof window.showOpenFilePicker === "function";
        case "savePicker": return typeof window.showSaveFilePicker === "function";
        case "localStorage": return !!window.localStorage;
        case "sessionStorage": return !!window.sessionStorage;
        case "fetch": return typeof window.fetch === "function";
        case "websocket": return typeof window.WebSocket === "function";
        case "clipboard": return !!nav.clipboard;
        case "clipboard-read": return !!nav.clipboard?.readText;
        case "clipboard-write": return !!nav.clipboard?.writeText;
        case "camera": case "microphone": return !!nav.mediaDevices?.getUserMedia;
        case "gpu": return !!nav.gpu?.requestAdapter;
        case "bluetooth": return !!nav.bluetooth?.requestDevice;
        case "usb": return !!nav.usb?.requestDevice;
        case "serial": return !!nav.serial?.requestPort;
        default: return false;
      }
    } catch (_) { return false; }
  }
  function failure(error) {
    try { return Module.cwWeb.string(String(error)); } catch (_) { return 0; }
  }
  function resource(kind, device, label, cleanup) {
    let closed = false;
    const r = {
      kind, device, label,
      check() { if (closed) throw new Error("Browser resource is closed"); },
      async close() {
        if (closed) return;
        closed = true;
        try { if (cleanup) await cleanup(r); }
        catch (error) { closed = false; throw error; }
      },
      disposeCandleResource() { r.close().catch(() => {}); }
    };
    return r;
  }
  function requireFeature(name) {
    if (!has(name)) throw new Error("Browser feature unavailable: " + name);
  }
  async function request(kind, option) {
    requireFeature(kind);
    switch (kind) {
      case "filePicker": case "savePicker": {
        const file = kind === "filePicker" ? (await showOpenFilePicker({multiple:false}))[0] :
          await showSaveFilePicker(option ? {suggestedName:option} : {});
        return resource(kind, file, file.name);
      }
      case "camera": case "microphone": {
        const stream = await nav.mediaDevices.getUserMedia({video:kind === "camera", audio:kind === "microphone" || option === "audio"});
        return resource(kind, stream, stream.getTracks().map(t => t.label).join(", "), r => {
          if (r.target?.srcObject === stream) r.target.srcObject = null;
          stream.getTracks().forEach(track => track.stop());
        });
      }
      case "gpu": {
        const adapter = await nav.gpu.requestAdapter();
        if (!adapter) throw new Error("No WebGPU adapter available");
        const device = await adapter.requestDevice();
        return resource(kind, device, adapter.info?.description || "WebGPU", () => device.destroy());
      }
      case "serial": {
        const rate = Number(option);
        if (!Number.isInteger(rate) || rate < 1 || rate > 4294967295) throw new RangeError("Invalid baud rate");
        const port = await nav.serial.requestPort();
        await port.open({baudRate:rate});
        return resource(kind, port, "Serial " + rate, async r => {
          if (r.reader) await r.reader.cancel();
          await port.close();
        });
      }
      case "usb": {
        const [vendorId, configuration, iface] = option.split(",").map(Number);
        if (![vendorId,configuration,iface].every(Number.isInteger) || vendorId < 0 || vendorId > 65535 ||
            configuration < 1 || configuration > 255 || iface < 0 || iface > 255) throw new RangeError("Invalid USB selection");
        const device = await nav.usb.requestDevice({filters:[{vendorId}]});
        await device.open();
        try {
          if (device.configuration?.configurationValue !== configuration) await device.selectConfiguration(configuration);
          await device.claimInterface(iface);
        } catch (error) { await device.close(); throw error; }
        return resource(kind, device, device.productName || "USB", () => device.close());
      }
      case "bluetooth": {
        const [service, characteristic] = option.split(",");
        const device = await nav.bluetooth.requestDevice({filters:[{services:[service]}]});
        const server = await device.gatt.connect();
        try {
          const primary = await server.getPrimaryService(service);
          const ch = await primary.getCharacteristic(characteristic);
          return resource(kind, ch, device.name || "Bluetooth", () => server.disconnect());
        } catch (error) { server.disconnect(); throw error; }
      }
      default: throw new Error("Unknown device type");
    }
  }
  async function act(id, target, op, option, ptr, n, index) {
    const api = Module.cwWeb;
    if (op === "permission") {
      if (!has("permissions")) return "unsupported";
      try { return (await nav.permissions.query({name:option})).state; }
      catch (error) { if (error instanceof TypeError) return "unsupported"; throw error; }
    }
    if (op === "clipboard-read") { requireFeature(op); return nav.clipboard.readText(); }
    if (op === "clipboard-write") { requireFeature(op); await nav.clipboard.writeText(option); return ""; }
    const r = api.get(id);
    if (op === "close") { await r.close(); return ""; }
    r.check();
    const d = r.device;
    if (op === "attach" && (r.kind === "camera" || r.kind === "microphone")) {
      const element = api.get(target);
      if (!(element instanceof HTMLMediaElement)) throw new Error("Expected a video or audio element");
      if (r.target && r.target.srcObject === d) r.target.srcObject = null;
      r.target = element;
      element.srcObject = d;
      return "";
    }
    if (op === "write") {
      const data = api.snapshot(ptr,n);
      switch (r.kind) {
        case "savePicker": {
          const writer = await d.createWritable();
          try { await writer.write(data); await writer.close(); }
          catch (error) { try { await writer.abort(); } catch (_) {} throw error; }
          return "";
        }
        case "serial": {
          const writer = d.writable.getWriter();
          try { await writer.write(data); } finally { writer.releaseLock(); }
          return "";
        }
        case "usb": {
          if (index < 1 || index > 15) throw new RangeError("Expected a USB endpoint from 1 to 15");
          const result = await d.transferOut(index, data);
          if (result.status !== "ok" || result.bytesWritten !== n) throw new Error("Incomplete USB write");
          return "";
        }
        case "bluetooth": await d.writeValueWithResponse(data); return "";
      }
    }
    if (op === "dispatch" && r.kind === "gpu") {
      if (r.busy || r.output) throw new Error("Consume the previous GPU result first");
      r.busy = true;
      try { r.output = await dispatch(d, option, api.snapshot(ptr,n), index); }
      finally { r.busy = false; }
      return "";
    }
    throw new Error("Unsupported " + op + " on " + r.kind);
  }
  async function read(id, index, length) {
    const r = Module.cwWeb.get(id);
    r.check();
    const d = r.device;
    switch (r.kind) {
      case "filePicker": case "savePicker": {
        const file = await d.getFile();
        if (file.size > 536870912) throw new RangeError("File exceeds 512 MiB");
        return new Uint8Array(await file.arrayBuffer());
      }
      case "serial": {
        const reader = r.reader = d.readable.getReader();
        try {
          const part = await reader.read();
          return part.done ? new Uint8Array() : part.value;
        } finally { reader.releaseLock(); r.reader = null; }
      }
      case "usb": {
        if (index < 1 || index > 15 || !length) throw new RangeError("Specify a USB endpoint and positive length");
        const result = await d.transferIn(index,length);
        if (result.status !== "ok") throw new Error("USB read failed: " + result.status);
        const data = result.data;
        return new Uint8Array(data.buffer, data.byteOffset, data.byteLength);
      }
      case "bluetooth": {
        const data = await d.readValue();
        return new Uint8Array(data.buffer, data.byteOffset, data.byteLength);
      }
      case "gpu": {
        if (!r.output) throw new Error("No WebGPU result available");
        const data = r.output; r.output = null; return data;
      }
      default: throw new Error("Unsupported read on " + r.kind);
    }
  }
  // A single read-write storage binding. A separate MAP_READ buffer keeps
  // device-local storage private until the shader has finished executing.
  async function dispatch(d, code, data, groups) {
    const size = data.byteLength;
    if (!size || size % 4 || size > d.limits.maxStorageBufferBindingSize)
      throw new RangeError("WebGPU input must be a nonempty multiple of four bytes within adapter limits");
    if (groups < 1 || groups > d.limits.maxComputeWorkgroupsPerDimension)
      throw new RangeError("Invalid WebGPU workgroup count");
    const module = d.createShaderModule({code});
    const pipeline = await d.createComputePipelineAsync({layout:"auto", compute:{module,entryPoint:"main"}});
    let storage, output;
    d.pushErrorScope("validation");
    try {
      storage = d.createBuffer({size,usage:GPUBufferUsage.STORAGE | GPUBufferUsage.COPY_DST | GPUBufferUsage.COPY_SRC});
      output = d.createBuffer({size,usage:GPUBufferUsage.MAP_READ | GPUBufferUsage.COPY_DST});
      d.queue.writeBuffer(storage,0,data);
      const group = d.createBindGroup({layout:pipeline.getBindGroupLayout(0), entries:[{binding:0,resource:{buffer:storage}}]});
      const encoder = d.createCommandEncoder();
      const pass = encoder.beginComputePass();
      pass.setPipeline(pipeline);
      pass.setBindGroup(0,group);
      pass.dispatchWorkgroups(groups);
      pass.end();
      encoder.copyBufferToBuffer(storage,0,output,0,size);
      d.queue.submit([encoder.finish()]);
      await output.mapAsync(GPUMapMode.READ);
      const bytes = new Uint8Array(output.getMappedRange()).slice();
      output.unmap();
      return bytes;
    } finally {
      storage?.destroy();
      output?.destroy();
      const error = await d.popErrorScope();
      if (error) throw new Error(error.message);
    }
  }
  return {has, request, act, read, failure};
})();
