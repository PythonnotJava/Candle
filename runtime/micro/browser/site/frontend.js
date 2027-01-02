const utf8 = new TextEncoder(),
  text = new TextDecoder();
export async function compiler(wasm, sdk) {
  const {
    instance: { exports: api },
  } = await WebAssembly.instantiate(wasm, {});
  return ({ source, arch = "riscv32", mcp = false, files = {} }) => {
    const all = { ...sdk, ...files, "project/main.candle": source };
    all["project/lib/device_tools.candle"] ??= sdk["sdk/pkgs/device_tools/lib/device_tools.candle"];
    const bytes = utf8.encode(JSON.stringify({ files: all, arch, mcp }));
    const at = api.reserve(bytes.length);
    new Uint8Array(api.memory.buffer, at, bytes.length).set(bytes);
    const size = api.build(),
      start = api.result_ptr();
    const result = JSON.parse(text.decode(new Uint8Array(api.memory.buffer, start, size)));
    if (result.error) throw Error(result.error);
    return result;
  };
}
