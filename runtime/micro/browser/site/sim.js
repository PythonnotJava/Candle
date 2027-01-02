// Instruction simulator for the subset emitted by machine.js. Device functions
// use the same C runtime built for wasm32. Hardware timing is not emulated.
import { locations, wide } from "./ir.js";
const float = new DataView(new ArrayBuffer(8));
function bits(x) {
  float.setFloat64(0, x, true);
  return float.getBigUint64(0, true);
}
function real(x) {
  float.setBigUint64(0, x, true);
  return float.getFloat64(0, true);
}
const pair = (a, b) => BigInt(a >>> 0) | (BigInt(b >>> 0) << 32n);
const sx = (v, n) => (v << (32 - n)) >> (32 - n);
const sleep = (n) => new Promise((done) => setTimeout(done, n));
export async function simulate(board, code, send, install) {
  const { bytes, calls, addresses } = code,
    arm = board.cfg.arch === "arm";
  const binary = new DataView(bytes.buffer, bytes.byteOffset, bytes.length);
  const r = new Uint32Array(32),
    sp = arm ? 13 : 2,
    lr = arm ? 14 : 1,
    first = arm ? 0 : 10;
  const base = board.base,
    stack = 0xf0000,
    ram = 0x31000,
    rom = 0x40000;
  const buffer = [],
    utf = new TextDecoder();
  let pc = base,
    cycles = 0,
    last = 0,
    delay = 0,
    paused = false,
    step = false,
    equal = false,
    virtual = 0;
  const env = {
    ...Object.fromEntries(
      ["sqrt", "floor", "ceil", "exp", "log", "sin", "cos", "pow"].map((k) => [k, Math[k]]),
    ),
    fabs: Math.abs,
    fmod: (x, y) => x % y,
    ldexp: (x, y) => x * 2 ** y,
    __multi3: (dest, a, b, c, d) => {
      const x =
        ((BigInt.asUintN(64, b) << 64n) | BigInt.asUintN(64, a)) *
        ((BigInt.asUintN(64, d) << 64n) | BigInt.asUintN(64, c));
      mem.setBigUint64(dest, x, true);
      mem.setBigUint64(dest + 8, x >> 64n, true);
    },
    host_clock: () => performance.now() * 1000 + virtual,
    host_wait: (us) => {
      virtual += us >>> 0;
      delay += us / 1000;
    },
    host_fault: () => {
      throw Error("程序已停止");
    },
    host_write: (p, n) => send({ out: utf.decode(heap.subarray(p, p + n), { stream: true }) }),
    host_uart: (ms) => {
      if (buffer.length) return buffer.shift();
      delay = Math.max(delay, ms || 0);
      return -1;
    },
    host_pin: (pin, high) => send({ pin, high }),
    host_pixels: (pin, p, n) => {
      send({ pixels: heap.slice(p, p + n), pin });
      return 0;
    },
    host_format: (p, n, x) => {
      const v = new TextEncoder().encode(String(x));
      heap.set(v.subarray(0, n - 1), p);
      heap[p + Math.min(n - 1, v.length)] = 0;
    },
    host_callback: (fn, p, index, kind) => {
      const keep = r.slice(),
        where = pc;
      r[lr] = 0;
      if (kind !== 1) r[first] = p;
      if (kind) {
        const a = kind === 1 ? first : arm ? 2 : first + 1;
        r[a] = Number(index & 0xffffffffn);
        r[a + 1] = Number(index >> 32n);
      }
      pc = fn & ~1;
      let count = 0;
      while (pc) {
        if (++count > 3000000) throw Error("回调超出仿真步数");
        cpu();
      }
      const ret = pair(r[first], r[first + 1]);
      r.set(keep);
      pc = where;
      return ret;
    },
  };
  const { instance } = await WebAssembly.instantiate(
    await (await fetch("./sim-" + board.cfg.pool + ".wasm")).arrayBuffer(),
    { env },
  );
  const api = instance.exports,
    heap = new Uint8Array(api.memory.buffer),
    mem = new DataView(heap.buffer);
  heap.set(bytes, rom);
  r[sp] = stack;
  function ptr(p) {
    p >>>= 0;
    if (p >= board.globals && p < board.globals + board.globalBytes) return ram + p - board.globals;
    if (p >= base && p < base + bytes.length) return rom + p - base;
    return p;
  }
  function external(call) {
    const name = call.target.slice(1);
    const fn = api[name];
    if (!fn) throw Error("仿真暂未提供 " + name);
    const word = (i) =>
      i < (arm ? 4 : 8) ? r[first + i] : mem.getUint32(r[sp] + (i - (arm ? 4 : 8)) * 4, true);
    const args = locations(
      call.args.map((t) => [t, ""]),
      arm,
    ).map(({ t, slot }, i) => {
      const a = word(slot);
      if (t === "ptr")
        return a >= base &&
          a < base + bytes.length &&
          [
            "candle_rt_async_future_new",
            "candle_rt_closure_new",
            "candle_rt_parallel_for",
            "candle_rt_parallel_for_reduce_add",
            "candle_rt_parallel_for_reduce",
            "candle_rt_parallel_fold_int",
            "candle_rt_parallel_fold_double",
          ].includes(name)
          ? a
          : ptr(a);
      if (!wide(t)) return a;
      const v = pair(a, word(slot + 1));
      return t === "double" && name !== "cm_alu" ? real(v) : BigInt.asIntN(64, v);
    });
    let out = fn(...args);
    if (call.result === "void") return;
    if (typeof out === "number" && call.result === "double") out = bits(out);
    if (typeof out === "bigint") {
      r[first] = Number(out & 0xffffffffn);
      r[first + 1] = Number(out >> 32n);
    } else r[first] = out;
  }
  function rw(store, reg, address) {
    const p = ptr(address);
    if (store) mem.setUint32(p, r[reg], true);
    else r[reg] = mem.getUint32(p, true);
  }
  function rv() {
    const old = pc,
      u = binary.getUint32(pc - base, true),
      d = (u >>> 7) & 31,
      s = (u >>> 15) & 31,
      t = (u >>> 20) & 31;
    pc += 4;
    switch (u & 127) {
      case 55:
        r[d] = u & 0xfffff000;
        break;
      case 19:
        r[d] = r[s] + (u >> 20);
        break;
      case 51:
        r[d] = r[s] + r[t];
        break;
      case 3:
        rw(false, d, r[s] + (u >> 20));
        break;
      case 35:
        rw(true, t, r[s] + (((u >> 25) << 5) | d));
        break;
      case 99:
        if (!r[s]) pc += 4;
        break;
      case 111:
        r[d] = pc;
        pc =
          old + (((u >> 31) << 20) | (u & 0xff000) | (((u >> 20) & 1) << 11) | (((u >>> 21) & 1023) << 1));
        break;
      case 103: {
        const dest = r[s];
        r[d] = pc;
        pc = dest & ~1;
        break;
      }
      default:
        throw Error("RV32 opcode 0x" + u.toString(16));
    }
    r[0] = 0;
  }
  function thumb() {
    const old = pc,
      u = binary.getUint16(pc - base, true);
    pc += 2;
    if (u === 0xb510) {
      r[sp] -= 8;
      rw(true, 4, r[sp]);
      rw(true, lr, r[sp] + 4);
    } else if (u === 0xbd10) {
      rw(false, 4, r[sp]);
      pc = mem.getUint32(r[sp] + 4, true) & ~1;
      r[sp] += 8;
    } else if ((u & 0xff00) === 0xb000) r[sp] += (u & 128 ? -4 : 4) * (u & 127);
    else if ((u & 0xf800) === 0x2000) r[(u >>> 8) & 7] = u & 255;
    else if ((u & 0xf800) === 0xa800) r[(u >>> 8) & 7] = r[sp] + 4 * (u & 255);
    else if ((u & 0xf000) === 0x9000) rw(!(u & 2048), (u >>> 8) & 7, r[sp] + 4 * (u & 255));
    else if (u === 0x2800) equal = !r[0];
    else if (u === 0xd001) {
      if (equal) pc += 4;
    } else if (u === 0x47e0) {
      r[lr] = pc | 1;
      pc = r[12] & ~1;
    } else if ((u & 0xff00) === 0x4400) r[(u & 7) | ((u >>> 4) & 8)] += r[(u >>> 3) & 15];
    else {
      const v = binary.getUint16(pc - base, true);
      pc += 2;
      if ((u & 0xffe0) === 0xf8c0) rw(!(u & 16), v >>> 12, r[u & 15] + (v & 4095));
      else if (!(v & 32768) && (u & 0xfb70) === 0xf240) {
        const d = (v >>> 8) & 15,
          x = ((u & 15) << 12) | (((u >>> 10) & 1) << 11) | (((v >>> 12) & 7) << 8) | (v & 255);
        r[d] = u & 128 ? (r[d] & 65535) | (x << 16) : x;
      } else if ((u & 0xf800) === 0xf000) {
        const s = (u >>> 10) & 1,
          a = 1 ^ s ^ ((v >>> 13) & 1),
          b = 1 ^ s ^ ((v >>> 11) & 1);
        if (v & 16384) r[lr] = pc | 1;
        pc = old + 4 + sx((s << 24) | (a << 23) | (b << 22) | ((u & 1023) << 12) | ((v & 2047) << 1), 25);
      } else throw Error("Thumb opcode " + u.toString(16));
    }
  }
  function cpu() {
    if (r[sp] < stack - board.cfg.stack) throw Error("仿真栈溢出");
    const call = calls.get(pc);
    cycles++;
    if (call && Object.hasOwn(board.symbols, call.target.slice(1))) {
      external(call);
      pc += 4;
      return;
    }
    if (pc < base || pc >= base + bytes.length) throw Error("无效跳转 0x" + pc.toString(16));
    if (arm) thumb();
    else rv();
  }
  const functions = [...addresses]
    .filter(
      ([k]) =>
        k.startsWith("@") &&
        !k.includes(":") &&
        !k.startsWith("@.") &&
        !Object.hasOwn(board.symbols, k.slice(1)),
    )
    .sort((a, b) => b[1] - a[1]);
  const state = () =>
    send({
      pc: pc.toString(16),
      cycles,
      paused,
      fn: functions.find(([, a]) => (a & ~1) <= pc)?.[0],
      used: Number(api.cm_pool_high_water()),
      stack: stack - r[sp],
    });
  let wake;
  install((msg) => {
    if (msg.bytes) buffer.push(...msg.bytes);
    if (msg.pause !== undefined) paused = msg.pause;
    if (msg.step) {
      step = true;
      paused = true;
    }
    wake?.();
  });
  while (pc) {
    if (!paused || step) {
      for (let i = 0; i < (step ? 1 : 48000) && pc && !delay; i++) cpu();
      step = false;
    }
    if (paused || performance.now() - last > 170) {
      last = performance.now();
      state();
    }
    const ms = paused ? 60000 : Math.min(delay, 1000);
    delay = 0;
    await new Promise((resolve) => {
      const id = setTimeout(resolve, ms);
      wake = () => {
        clearTimeout(id);
        resolve();
      };
    });
  }
  state();
  send({ done: r[first] | 0 });
}
