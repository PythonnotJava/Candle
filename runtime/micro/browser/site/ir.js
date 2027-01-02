// Decode only the IR produced by the matching Candle compiler. Unknown
// instructions and unresolved host symbols fail the build, never become NOPs.
export const ops =
  "add sub mul sdiv srem and or xor shl ashr lshr eq ne slt sle sgt sge ult ule ugt uge fadd fsub fmul fdiv oeq une olt ole ogt oge sitofp fptosi fneg uitofp fptoui udiv urem".split(
    " ",
  );
export const wide = (t) => t === "i64" || t === "double";
const pair = (s) => s.trim().split(/\s+/);
const args = (s) => (s ? s.split(",").map(pair) : []);
function parse(raw) {
  const m = raw.match(/^(?:(%\S+) = )?(\w+)(?: (.*))?$/);
  if (!m) throw Error("无法识别中间代码 " + raw);
  const [, d, op, r = ""] = m,
    z = { op, d, raw };
  const w = r.split(/[, ]+/);
  let a;
  if (op === "alloca") return { ...z, n: r.startsWith("[") ? +w[0].slice(1) * 4 : wide(w[0]) ? 8 : 4 };
  if (op === "call") {
    a = r.match(/^(\w+) ([@%][^ (]+)\((.*)\)$/);
    if (a) return { ...z, t: a[1], target: a[2], args: args(a[3]) };
  }
  if (op === "load") return { ...z, t: w[0], p: w[2] };
  if (op === "store") return { ...z, t: w[0], v: w[1], p: w[3] };
  if (op === "ret") return { ...z, t: w[0], v: w[1] };
  if (op === "br")
    return w[0] === "label" ? { ...z, yes: w[1] } : { ...z, test: w[1], yes: w[3], no: w[5] };
  if (op === "switch")
    return {
      ...z,
      test: w[1],
      no: w[3],
      choices: [...r.matchAll(/i\d+ (-?\d+), label (%\w+)/g)].map((x) => x.slice(1)),
    };
  if (op === "phi")
    return { ...z, t: w[0], edges: [...r.matchAll(/\[\s*([^,]+),\s*(%\w+)\s*\]/g)].map((x) => x.slice(1)) };
  if (op === "getelementptr") {
    a = r.match(/^inbounds \[\d+ x (ptr|i8|i64)\], ptr (\S+), i64 0, i64 (\d+)$/);
    if (a) return { ...z, t: "ptr", p: a[2], offset: +a[3] * { ptr: 4, i8: 1, i64: 8 }[a[1]] };
  }
  if (
    [
      "trunc",
      "sext",
      "zext",
      "bitcast",
      "inttoptr",
      "ptrtoint",
      "sitofp",
      "uitofp",
      "fptosi",
      "fptoui",
    ].includes(op)
  )
    return { ...z, t: w[3], from: w[0], v: w[1] };
  if (op === "select") return { ...z, t: w[2], test: w[1], a: w[3], b: w[5] };
  if (op === "fcmp" || op === "icmp")
    return { ...z, op: "calc", code: w[0], t: "i1", from: w[1], a: w[2], b: w[3] };
  if (ops.includes(op)) return { ...z, op: "calc", code: op, t: w[0], from: w[0], a: w[1], b: w[2] || "0" };
  if (op === "unreachable") return z;
  throw Error("尚未支持指令 " + raw);
}
function normalize(ir) {
  // Replace native LLVM i128 fast paths by their exact, checked Candle fallback.
  return ir
    .replace(
      /(%fx\d+) = call \{i64, i1\} @\.candle\.(\w+_FixedOps__(calc|cast))\.(\d+)\.(\d+)\.(\d+)\.(\d+)\(i64 (\S+), i64 ([^)]+)\)\s+(%\w+) = extractvalue \{i64, i1\} \1, 0\s+(%\w+) = extractvalue \{i64, i1\} \1, 1/g,
      (_, id, name, kind, src, dst, op, mode, x, y, out, bad) =>
        out +
        " = call i64 @" +
        name +
        "(i64 " +
        x +
        ", i64 " +
        (kind === "calc" ? y + ", i64 " + src + ", i64 " + (+op - 1) : src + ", i64 " + dst) +
        ", i64 " +
        mode +
        ")\n  " +
        bad +
        " = call i1 @candle_rt_exception_has()",
    )
    .replace(
      /(switch [^\n]+\[)\s*\n([^\]]+)\]/g,
      (_, top, rows) => top + " " + rows.trim().replace(/\s+/g, " ") + " ]",
    );
}
export function decode(ir) {
  const raw = normalize(ir),
    functions = new Map(),
    globals = new Map(),
    data = new Map();
  for (const m of raw.matchAll(/^(@\S+) = (.+)$/gm)) {
    const [_, key, desc] = m;
    if (desc.startsWith("internal global")) {
      globals.set(key, globals.size * 8);
      continue;
    }
    let str = desc.match(/\[(\d+) x i8\] c"(.*)",/);
    if (str) {
      const bytes = Uint8Array.from(
        str[2].replace(/\\([0-9a-fA-F]{2})/g, (_, h) => String.fromCharCode(parseInt(h, 16))),
        (ch) => ch.charCodeAt(0),
      );
      if (bytes.length !== +str[1]) throw Error("字符串编码错误 " + key);
      data.set(key, bytes);
      continue;
    }
    if (desc.includes("x i64]")) {
      const items = [...desc.matchAll(/i64 (-?\d+)/g)];
      data.set(key, new Uint8Array(new BigInt64Array(items.map((x) => BigInt(x[1]))).buffer));
    }
  }
  for (const m of raw.matchAll(/^define [^@\n]+(@[^\s(]+)\(([^)]*)\)[^{]*\{([\s\S]*?)^\}/gm)) {
    const [, name, params, body] = m;
    functions.set(name, { name, params: args(params), body });
  }
  const keep = new Map();
  function visit(name) {
    if (!functions.has(name) || keep.has(name)) return;
    const f = functions.get(name);
    keep.set(name, f);
    let label = "";
    f.code = [];
    f.edges = new Map();
    f.labels = new Map();
    for (const line of f.body.split("\n")) {
      const raw = line.trim();
      if (!raw || raw[0] === ";") continue;
      if (raw.endsWith(":")) {
        label = "%" + raw.slice(0, -1);
        f.labels.set(label, f.code.length);
        f.code.push({ op: "label", key: label });
        continue;
      }
      const z = parse(raw);
      z.block = label;
      f.code.push(z);
      if (z.edges)
        for (const [v, pred] of z.edges) {
          const key = pred + ">" + label,
            edges = f.edges.get(key) || [];
          edges.push({ v, d: z.d, t: z.t });
          f.edges.set(key, edges);
        }
      if (z.target) visit(z.target);
      for (const x of raw.matchAll(/@[\w.]+/g)) visit(x[0]);
    }
  }
  visit("@main");
  if (!keep.size) throw Error("缺少 int main() 或 MCP 入口。");
  return { functions: keep, globals, data };
}
const bits = new DataView(new ArrayBuffer(8));
export function literal(v, t) {
  if (v === "true") return 1n;
  if (v === "null" || v === "false" || v === "zeroinitializer") return 0n;
  if (t === "double" && !/^0x/i.test(v)) {
    bits.setFloat64(0, Number(v), true);
    return bits.getBigUint64(0, true);
  }
  return BigInt.asUintN(64, BigInt(v));
}
export function locations(args, arm) {
  let n = 0;
  return args.map(([t, v]) => {
    const size = wide(t) ? 2 : 1;
    if (arm && size === 2 && n % 2) n++;
    const slot = n;
    n += size;
    return { t, v, size, slot };
  });
}
