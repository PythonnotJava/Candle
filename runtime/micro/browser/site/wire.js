// Wire-compatible with runtime/rpc.c. Preserve 64-bit integer values.
const enc = new TextEncoder();
export function crc(data) {
  let c = 65535;
  for (const b of data) {
    c ^= b << 8;
    for (let i = 0; i < 8; i++) c = ((c << 1) ^ (c & 32768 ? 4129 : 0)) & 65535;
  }
  return c;
}
function ensure(ok, msg) {
  if (!ok) throw Error(msg);
}
function serialize(tag, seq, tool, input) {
  const args = { ...tool.defaults, ...input };
  ensure(input && typeof input === "object" && !Array.isArray(input), "参数应为 JSON 对象");
  ensure(
    Object.keys(args).length === tool.order.length && tool.order.every((k) => Object.hasOwn(args, k)),
    "所需参数 " + tool.order.join(", "),
  );
  const bytes = new Uint8Array(400),
    v = new DataView(bytes.buffer);
  v.setUint32(0, seq, true);
  v.setBigUint64(4, BigInt(tag), true);
  v.setUint16(12, tool.index, true);
  let p = 14;
  function put(s, x, k) {
    const msg = k + " 需要 " + s.type;
    switch (s.type) {
      case "integer": {
        ensure(
          Number.isSafeInteger(x) || (typeof x === "string" && /^-?\d+$/.test(x)),
          msg + "，大整数请用十进制字符串",
        );
        const b = BigInt(x);
        ensure(BigInt.asIntN(64, b) === b, "整数超出范围");
        v.setBigInt64(p, b, true);
        p += 8;
        break;
      }
      case "number":
        ensure(Number.isFinite(x), msg);
        v.setFloat64(p, x, true);
        p += 8;
        break;
      case "boolean":
        ensure(typeof x === "boolean", msg);
        bytes[p++] = +x;
        break;
      case "string": {
        ensure(typeof x === "string", msg);
        const a = enc.encode(x);
        v.setUint16(p, a.length, true);
        bytes.set(a, p + 2);
        p += a.length + 2;
        break;
      }
      case "array":
        ensure(Array.isArray(x) && x.length <= 32, msg + "，最多 32 项");
        bytes[p++] = x.length;
        x.forEach((a) => put(s.items, a, k));
        break;
      case "object":
        ensure(
          x && typeof x === "object" && !Array.isArray(x) && Object.keys(x).length === s.required.length,
          msg,
        );
        for (const f of s.required) put(s.properties[f], x[f], f);
        break;
      default:
        throw Error(msg);
    }
    ensure(p <= 398, "参数载荷超过 384 字节");
  }
  for (const k of tool.order) put(tool.tool.inputSchema.properties[k], args[k], k);
  v.setUint16(p, crc(bytes.subarray(0, p)), true);
  return enc.encode(
    "~" + Array.from(bytes.subarray(0, p + 2), (b) => b.toString(16).padStart(2, "0")).join("") + "\n",
  );
}
function unpack(data, schema) {
  const view = new DataView(data.buffer, data.byteOffset, data.length);
  let p = 0;
  function read(s) {
    const at = p;
    switch (s?.type) {
      case "integer": {
        p += 8;
        const b = view.getBigInt64(at, true);
        return Number.isSafeInteger(Number(b)) ? Number(b) : String(b);
      }
      case "number": {
        p += 8;
        const n = view.getFloat64(at, true);
        ensure(Number.isFinite(n), "非有限结果");
        return n;
      }
      case "boolean":
        return !!view.getUint8(p++);
      case "string": {
        p += 2 + view.getUint16(at, true);
        return new TextDecoder().decode(data.slice(at + 2, p));
      }
      case "array":
        return Array.from({ length: view.getUint8(p++) }, () => read(s.items));
      case "object":
        return Object.fromEntries(s.required.map((f) => [f, read(s.properties[f])]));
      default:
        return null;
    }
  }
  const result = read(schema);
  ensure(p === data.length, "结果帧长度异常");
  return result;
}
export class Wire {
  constructor(write, line) {
    this.write = write;
    this.line = line;
    this.text = "";
  }
  receive(s) {
    this.text += s.replaceAll("\r", "");
    let at;
    while ((at = this.text.indexOf("\n")) >= 0) {
      const line = this.text.slice(0, at);
      this.text = this.text.slice(at + 1);
      if (!line) continue;
      if (!/^~(?:[a-fA-F0-9]{2}){7,400}$/.test(line)) {
        this.line(line);
        continue;
      }
      const b = Uint8Array.from(line.slice(1).match(/../g), (h) => parseInt(h, 16)),
        v = new DataView(b.buffer);
      const q = this.pending;
      if (!q || q.seq !== v.getUint32(0, true)) continue;
      if (crc(b.subarray(0, -2)) !== v.getUint16(b.length - 2, true)) continue;
      try {
        if (b[4] === 4) throw Error(unpack(b.subarray(5, -2), { type: "string" }));
        if (b[4])
          throw Error(
            [
              "",
              "工具目录和板上固件不匹配，请重新编译烧录",
              "参数编码错误",
              "工具不存在",
              "",
              "Candle 异常",
              "返回值过大",
            ][b[4]] || "设备错误",
          );
        q.resolve(unpack(b.subarray(5, -2), q.schema));
      } catch (e) {
        q.reject(e);
      }
    }
    if (this.text.length > 2048) {
      this.line(this.text);
      this.text = "";
    }
  }
  close() {
    this.pending?.reject(Error("连接已关闭"));
    this.text = "";
  }
  async call(catalog, name, args) {
    ensure(!this.pending, "上一条命令仍在执行");
    const tool = catalog?.tools[name];
    ensure(tool?.tool, "未注册的工具");
    const seq = crypto.getRandomValues(new Uint32Array(1))[0];
    const msg = serialize(catalog.tag, seq, tool, args);
    let timer;
    try {
      return await new Promise((resolve, reject) => {
        this.pending = { seq, schema: tool.tool.outputSchema, resolve, reject };
        timer = setTimeout(() => reject(Error("等待超时，设备可能仍在执行")), tool.timeout || 30000);
        Promise.resolve(this.write(msg)).catch(reject);
      });
    } finally {
      clearTimeout(timer);
      this.pending = null;
    }
  }
}
