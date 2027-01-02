// Byte-level STM32 ROM double. Never opens a local device.
import { stm, layout } from "../site/flash.js";
import assert from "node:assert/strict";
import fs from "node:fs";
const read = (f) => new Uint8Array(fs.readFileSync(new URL("../site/" + f, import.meta.url)));
const table = read("esp32c3-part.rom");
assert(layout(table, read("esp32c3-adc.rom").length));
assert(!layout(table, 1 << 24));
const overlap = table.slice();
overlap.set([0xaa, 0x50, 1, 2, 0, 0, 1, 0, 0, 16, 0, 0], 96);
assert(!layout(overlap, 65536));
assert(!layout(new Uint8Array(4096).fill(255), 65536));
const sample = Uint8Array.from({ length: 1211 }, (_, i) => i % 251);
sample.set([0, 80, 0, 32, 21, 0, 0, 8]);
function rom(chip, cap, erase, broken = false) {
  const flash = new Uint8Array(cap * 1024);
  let q,
    action = "sync",
    op,
    address;
  const emit = (...bytes) => q.enqueue(Uint8Array.from(bytes));
  const base = 0x08000000;
  const verify = (b) =>
    assert.equal(
      b.reduce((x, y) => x ^ y, 0),
      0,
    );
  const state = { erased: [], closed: false, jumped: false, flash };
  return Object.assign(state, {
    open: async (options) => assert.equal(options.parity, "even"),
    close: async () => {
      state.closed = true;
    },
    readable: new ReadableStream({
      start(c) {
        q = c;
      },
    }),
    writable: new WritableStream({
      write(data) {
        const b = [...data],
          a = action;
        action = "command";
        if (a === "sync") {
          assert.deepEqual(b, [127]);
          emit(121);
        } else if (a === "command") {
          op = b[0];
          assert.equal(b[1], 255 ^ op);
          emit(121);
          if (op === 0) emit(6, 49, 0, 2, 17, 33, 49, erase, 121);
          else if (op === 2) emit(1, chip >> 8, chip & 255, 121);
          else action = op === erase ? "pages" : "address";
        } else if (a === "pages") {
          verify(b);
          const n = erase === 67 ? 1 : 2;
          const words = [];
          for (let i = 0; i < b.length - 1; i += n) words.push(n === 1 ? b[i] : b[i] * 256 + b[i + 1]);
          assert.equal(words.shift(), words.length - 1);
          for (const p of words) {
            state.erased.push(p);
            flash.fill(255, p * 1024, p * 1024 + 1024);
          }
          emit(121);
        } else if (a === "address") {
          verify(b);
          address = new DataView(data.buffer).getUint32(0);
          if (op === 33) {
            assert.equal(address, base);
            state.jumped = true;
          } else action = op === 17 ? "read" : "write";
          emit(121);
        } else if (a === "read") {
          assert.equal(b[1], b[0] ^ 255);
          emit(121);
          if (address === 0x1ffff7e0) {
            emit(cap, 0);
            return;
          }
          const out = flash.slice(address - base, address - base + b[0] + 1);
          if (broken) out[0] ^= 1;
          emit(...out);
        } else {
          verify(b);
          assert.equal(b.length, b[0] + 3);
          assert.equal((b.length - 2) % 4, 0);
          flash.set(b.slice(1, -1), address - base);
          emit(121);
        }
      },
    }),
  });
}
for (const [chip, cap, board, erase] of [
  [0x412, 32, "stm32f103c6", 67],
  [0x410, 64, "stm32f103c8", 68],
]) {
  const run = (p) =>
    stm(
      p,
      board,
      sample,
      () => {},
      (x) => assert(x >= 0 && x <= 100),
    );
  const p = rom(chip, cap, erase);
  await run(p);
  assert.deepEqual(p.erased, [0, 1]);
  assert(p.closed && p.jumped);
  assert.deepEqual(p.flash.slice(0, sample.length), sample);
  assert.equal(p.flash[2048], 0);
  for (const invalid of [rom(0x400, cap, erase), rom(chip, 128, erase)]) {
    await assert.rejects(run(invalid), /不匹配|容量不符/);
    assert(invalid.closed && !invalid.erased.length);
  }
  const bad = rom(chip, cap, erase, true);
  await assert.rejects(run(bad), /回读失败/);
  assert(bad.closed && !bad.jumped);
  console.log(board, "ROM, page erase, readback and guard tests OK");
}
