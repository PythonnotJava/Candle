import { assemble } from "../site/link.js";
import { simulate } from "../site/sim.js";
import fs from "node:fs";
import assert from "node:assert/strict";
const read = (p) => fs.readFileSync(new URL("../site/" + p, import.meta.url));
globalThis.fetch = async (p) => new Response(read(p));
for (const b of ["esp32c3", "stm32f103c6", "stm32f103c8"]) {
  for (const f of ["blink", "async", "stress", "parallel", "bytes", "fixed", "flow", "device_tools"]) {
    if ((f === "flow" && b !== "esp32c3") || (b.endsWith("6") && !["blink", "async", "stress"].includes(f)))
      continue;
    const board = JSON.parse(read(b + (f === "flow" ? "-adc" : "") + ".json"));
    const ir = fs.readFileSync(new URL("../../.local/" + f + ".ll", import.meta.url), "utf-8");
    const app = assemble(ir, board);
    let result = "",
      events = 0;
    try {
      await simulate(
        board,
        app,
        (msg) => {
          if (msg.out) result += msg.out;
          if (msg.done !== undefined) result += " exit " + msg.done;
          if (msg.pixels && ++events === 2) throw Error("frames ready");
          if (msg.pc && f === "device_tools" && msg.cycles > 10) throw Error("tools ready");
          if (msg.cycles > 1e7) throw Error("timeout");
        },
        () => {},
      );
    } catch (e) {
      result += e.message;
    }
    console.log(b, f, result.slice(-106).replaceAll("\n", " "));
    const marker = {
      blink: "verified pin",
      async: "timers-ok",
      stress: "stress-ok 600",
      parallel: "4950",
      bytes: "typed-data-ok",
      fixed: "fixed-ok",
      flow: "frames ready",
      device_tools: "tools ready",
    };
    assert.ok(result.includes(marker[f]), b + " " + f + ": " + result);
    if (!["flow", "device_tools"].includes(f)) assert.ok(result.endsWith(" exit 0"));
  }
}
