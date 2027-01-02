import { Machine } from "./machine.js";
import { decode, literal, locations, ops, wide } from "./ir.js";
const align = (n, a) => Math.ceil(n / a) * a;
function emit(f, m) {
  const locals = new Map(),
    constants = new Map();
  const label = (k) => f.name + ":" + k;
  let reserved = 8;
  for (const z of f.code) {
    if (z.args)
      for (const a of locations(z.args, m.arm))
        reserved = Math.max(reserved, (a.slot + a.size - m.args) * 4);
  }
  let top = align(reserved, 8);
  function local(k, t, bytes = 0) {
    const size = bytes || (wide(t) ? 8 : 4);
    top = align(top, Math.min(size, 8));
    locals.set(k, { at: top, t, ref: bytes !== 0 });
    top += size;
  }
  for (const [t, k] of f.params) local(k, t);
  for (const z of f.code) {
    if (!z.d) continue;
    if (
      z.op === "calc" &&
      ["add", "or", "fadd"].includes(z.code) &&
      ["0", "false", "0.0"].includes(z.a) &&
      !z.b.startsWith("%")
    ) {
      constants.set(z.d, literal(z.b, z.t));
      z.skip = true;
      continue;
    }
    local(z.d, z.t, z.n);
  }
  const frame = align(top + 8, 16);
  if (frame > m.board.cfg.stack - 512) throw Error("栈空间不足 " + f.name);
  m.at(f.name, true);
  m.frame(frame, false);
  function put(d, t, r = 0) {
    if (!d || t === "void") return;
    const a = locals.get(d);
    m.save(r, a.at);
    if (wide(t)) m.save(r + 1, a.at + 4);
  }
  function get(v, t, r = 0, part = 0) {
    const slot = locals.get(v);
    if (slot) {
      if (part && !wide(slot.t)) return m.imm(r, 0);
      if (slot.ref) m.address(r, slot.at);
      else m.load(r, slot.at + 4 * part);
    } else if (v?.startsWith("@")) m.imm(r, part ? 0 : v);
    else {
      const n = constants.get(v) ?? literal(v, t);
      m.imm(r, Number(BigInt.asIntN(32, n >> BigInt(part * 32))));
    }
  }
  function copy(v, t, r = 0) {
    get(v, t, r);
    if (wide(t)) get(v, t, r + 1, 1);
  }
  function call(target, args, result) {
    // Stack arguments are outside the register window, including split RV32 pairs.
    for (const { t, v, size, slot } of locations(args, m.arm)) {
      for (let i = 0; i < size; i++) {
        if (slot + i < m.args) get(v, t, slot + i, i);
        else {
          get(v, t, 8, i);
          m.save(8, (slot + i - m.args) * 4);
        }
      }
    }
    m.calls.set(m.here(), { target, args: args.map((a) => a[0]), result });
    if (target.startsWith("%")) {
      get(target, "ptr", 8);
      m.indirect();
    } else m.branch(target, true);
  }
  function alu(op, a, b, t = "i64") {
    const index = ops.indexOf(op);
    if (index < 0) throw Error("不支持运算 " + op);
    call(
      "@cm_alu",
      [
        [t === "double" ? "double" : "i64", a],
        [t === "double" ? "double" : "i64", b],
        ["i32", String(index)],
      ],
      "i64",
    );
  }
  for (const { v, slot, size } of locations(f.params, m.arm)) {
    for (let i = 0; i < size; i++) {
      const word = slot + i;
      if (word >= m.args) m.load(8, frame + (word - m.args) * 4);
      m.save(word < m.args ? word : 8, locals.get(v).at + 4 * i);
    }
  }
  for (const [i, z] of f.code.entries()) {
    const { d, t, op, v } = z;
    if (z.skip || op === "alloca" || op === "phi") continue;
    const edge = (k) => {
      for (const e of f.edges.get(z.block + ">" + k) || []) {
        copy(e.v, e.t);
        put(e.d, e.t);
      }
    };
    const jump = (k) => {
      edge(k);
      m.branch(label(k));
    };
    try {
      switch (op) {
        case "label":
          m.label(label(z.key));
          break;
        case "br":
          if (z.test) {
            const choice = label("then" + i);
            get(z.test, "i1");
            m.nonzero(choice);
            jump(z.no);
            m.label(choice);
          }
          jump(z.yes);
          break;
        case "switch":
          for (const [n, dest] of z.choices) {
            alu("eq", z.test, n);
            if (f.edges.has(z.block + ">" + dest)) throw Error("switch phi");
            m.nonzero(label(dest));
          }
          jump(z.no);
          break;
        case "ret":
          if (t !== "void") copy(v, t);
          m.frame(frame, true);
          break;
        case "unreachable":
          m.branch(m.here());
          break;
        case "load":
        case "store": {
          const location = locals.get(z.p);
          const direct = location?.ref,
            off = direct ? location.at : 0,
            base = direct ? 10 : 8;
          if (!direct) get(z.p, "ptr", 8);
          if (op === "store") copy(v, t);
          for (let n = 0; n < (wide(t) ? 2 : 1); n++) m.mem(op === "store", n, off + n * 4, base);
          put(d, t);
          break;
        }
        case "getelementptr":
          if (z.offset) alu("add", z.p, String(z.offset));
          else get(z.p, "ptr");
          put(d, "ptr");
          break;
        case "select": {
          const l = label("pick" + i),
            end = l + "end";
          get(z.test, "i1");
          m.nonzero(l);
          copy(z.b, t);
          m.branch(end);
          m.label(l);
          copy(z.a, t);
          m.label(end);
          put(d, t);
          break;
        }
        case "call":
          call(z.target, z.args, t);
          put(d, t);
          break;
        case "calc":
          alu(z.code, z.a, z.b, z.from);
          put(d, t);
          break;
        case "fptosi":
        case "fptoui":
        case "sitofp":
        case "uitofp":
          alu(op, v, "0", z.from);
          put(d, t);
          break;
        case "sext":
        case "trunc":
        case "zext":
        case "bitcast":
        case "inttoptr":
        case "ptrtoint": {
          if (op === "sext" && z.from !== "i64") throw Error("不支持的有符号扩展 " + z.from);
          if (op === "trunc" && ["i1", "i8", "i16"].includes(t))
            alu("and", v, String(2 ** Number(t.slice(1)) - 1));
          else copy(v, t);
          put(d, t);
          break;
        }
        default:
          throw Error("unsupported " + op);
      }
    } catch (e) {
      throw Error(f.name + " · " + (z.raw || op) + "\n" + e.message);
    }
  }
  return frame;
}
export function assemble(ir, board) {
  const program = decode(ir),
    m = new Machine(board);
  if (program.globals.size * 8 > board.globalBytes) throw Error("静态变量超过可分配空间");
  m.branch("@main");
  for (const [key, off] of program.globals) m.addresses.set(key, board.globals + off);
  for (const [key, s] of program.data) {
    m.align(8);
    m.at(key);
    m.storage.set(s, m.pc);
    m.pc += s.length;
  }
  const frames = {};
  for (const f of program.functions.values()) {
    m.align(4);
    frames[f.name] = emit(f, m);
  }
  const bytes = m.finish();
  return { bytes, frames, calls: m.calls, addresses: m.addresses };
}
export async function firmware(board, template, bytes) {
  if (bytes.length > board.capacity) throw Error("固件空间不足");
  const esp = board.cfg.platform === "esp-idf";
  const image = new Uint8Array(esp ? template.length : board.offset + bytes.length);
  image.set(template);
  image.set(bytes, board.offset);
  if (esp) {
    if (image[0] !== 233 || image[23] !== 1) throw Error("ESP 镜像头不正确");
    let xor = 239;
    for (const [start, size] of board.segments) for (let i = start; i < start + size; i++) xor ^= image[i];
    image[image.length - 33] = xor;
    const digest = await crypto.subtle.digest("SHA-256", image.subarray(0, -32));
    image.set(new Uint8Array(digest), image.length - 32);
  }
  return image;
}
