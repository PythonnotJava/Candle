// Fixed-width emission makes all branch displacements independent of link order.
// Logical registers 0..7 carry ABI argument words. 8 and 9 are scratch.
export class Machine {
  constructor(board) {
    this.board = board;
    this.arm = board.cfg.arch === "arm";
    this.args = this.arm ? 4 : 8;
    this.storage = new Uint8Array(board.capacity);
    this.view = new DataView(this.storage.buffer);
    this.pc = 0;
    this.addresses = new Map(Object.entries(board.symbols).map(([k, v]) => ["@" + k, v]));
    this.patches = [];
    this.calls = new Map();
  }
  here() {
    return this.board.base + this.pc;
  }
  at(name, fn = false) {
    this.addresses.set(name, this.here() | (this.arm && fn ? 1 : 0));
  }
  resolve(key) {
    if (typeof key === "number") return key;
    if (!this.addresses.has(key)) throw Error("目标运行时未提供 " + key + "。请检查开发板或所用标准库。");
    return this.addresses.get(key);
  }
  align(n) {
    this.pc = Math.ceil(this.pc / n) * n;
  }
  h(x) {
    this.view.setUint16(this.pc, x, true);
    this.pc += 2;
  }
  w(x) {
    this.view.setUint32(this.pc, x, true);
    this.pc += 4;
  }
  label(name) {
    this.at(name);
  }
  finish() {
    const end = this.pc;
    for (const [pos, write] of this.patches) {
      this.pc = pos;
      write();
    }
    this.pc = end;
    return this.storage.slice(0, this.pc);
  }
  reg(i) {
    return this.arm
      ? [0, 1, 2, 3, 4, 5, 6, 7, 12, 4, 13, 14][i]
      : [10, 11, 12, 13, 14, 15, 16, 17, 5, 6, 2, 1][i];
  }
  imm(i, value, force = false) {
    const r = this.reg(i);
    if (typeof value !== "number") {
      this.patches.push([this.pc, () => this.imm(i, this.resolve(value), true)]);
      this.pc += 8;
      return;
    }
    const x = value | 0;
    if (this.arm) {
      if (!force && r < 8 && x >= 0 && x < 256) {
        this.h(0x2000 | (r << 8) | x);
        return;
      }
      for (let n = 0; n < 2; n++) {
        const u = (x >>> (16 * n)) & 65535;
        if (n && !u && !force) break;
        this.h((n ? 0xf2c0 : 0xf240) | (((u >> 11) & 1) << 10) | (u >> 12));
        this.h((((u >> 8) & 7) << 12) | (r << 8) | (u & 255));
      }
    } else {
      const hi = (x + 2048) & 0xfffff000,
        lo = x & 4095;
      if (force || hi) this.w(hi | (r << 7) | 0x37);
      if (force || lo || !hi) this.w((lo << 20) | ((hi || force ? r : 0) << 15) | (r << 7) | 0x13);
    }
  }
  address(i, off) {
    const r = this.reg(i);
    if (this.arm && r < 8 && off <= 1020 && !(off % 4)) {
      this.h(0xa800 | (r << 8) | (off / 4));
      return;
    }
    if (!this.arm && off <= 2047) {
      this.w((off << 20) | (2 << 15) | (r << 7) | 0x13);
      return;
    }
    this.imm(i, off);
    if (this.arm) this.h(0x4400 | ((r & 8) << 4) | (13 << 3) | (r & 7));
    else this.w((2 << 20) | (r << 15) | (r << 7) | 0x33);
  }
  mem(store, i, off, base = 10) {
    const r = this.reg(i),
      b = this.reg(base);
    if (off < 0 || off % 4 || off > (this.arm ? 4095 : 2047)) throw Error("单个函数栈帧过大，请拆分函数。");
    if (this.arm) {
      if (b === 13 && r < 8 && off <= 1020) this.h((store ? 0x9000 : 0x9800) | (r << 8) | (off / 4));
      else {
        this.h((store ? 0xf8c0 : 0xf8d0) | b);
        this.h((r << 12) | off);
      }
    } else if (store)
      this.w(((off >> 5) << 25) | (r << 20) | (b << 15) | (2 << 12) | ((off & 31) << 7) | 0x23);
    else this.w((off << 20) | (b << 15) | (2 << 12) | (r << 7) | 3);
  }
  load(i, off, b) {
    this.mem(false, i, off, b);
  }
  save(i, off, b) {
    this.mem(true, i, off, b);
  }
  frame(size, exit) {
    if (this.arm) {
      if (!exit) this.h(0xb510);
      for (let n = size - 8; n > 0; n -= 508) this.h((exit ? 0xb000 : 0xb080) | (Math.min(n, 508) / 4));
      if (exit) this.h(0xbd10);
    } else {
      if (size > 2032) throw Error("函数栈帧超出 RV32 限制，请拆分函数");
      if (exit) this.load(11, size - 4);
      this.w(((exit ? size : -size) << 20) | (2 << 15) | (2 << 7) | 0x13);
      if (!exit) this.save(11, size - 4);
      else this.w(0x8067);
    }
  }
  branch(target, link = false) {
    const pos = this.pc;
    this.patches.push([
      pos,
      () => {
        const delta = (this.resolve(target) & ~1) - this.here() - (this.arm ? 4 : 0);
        if (this.arm) {
          if (delta < -16777216 || delta >= 16777216) throw Error("Thumb jump range");
          const sign = (delta >>> 24) & 1,
            j1 = 1 ^ ((delta >>> 23) & 1) ^ sign,
            j2 = 1 ^ ((delta >>> 22) & 1) ^ sign;
          this.h(0xf000 | (sign << 10) | ((delta >>> 12) & 1023));
          this.h((link ? 0xd000 : 0x9000) | (j1 << 13) | (j2 << 11) | ((delta >>> 1) & 2047));
        } else {
          if (delta < -1048576 || delta >= 1048576) throw Error("RV32 jump range");
          this.w(
            (((delta >> 20) & 1) << 31) |
              (((delta >> 1) & 1023) << 21) |
              (((delta >> 11) & 1) << 20) |
              (delta & 0xff000) |
              (link ? 0xef : 0x6f),
          );
        }
      },
    ]);
    this.pc += 4;
  }
  indirect() {
    if (this.arm) this.h(0x47e0);
    else this.w((5 << 15) | 0xe7);
  }
  nonzero(label) {
    if (this.arm) {
      this.h(0x2800);
      this.h(0xd001);
    } else this.w((10 << 15) | (4 << 8) | 0x63);
    this.branch(label);
  }
}
