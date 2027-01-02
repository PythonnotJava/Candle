import { assemble, firmware } from "../site/link.js";
import fs from "node:fs";
const temp = new URL("../../.local/", import.meta.url);
for (const b of ["esp32c3", "stm32f103c6", "stm32f103c8"]) {
  for (const f of [
    "async",
    "blink",
    "flow",
    "strip",
    "stress",
    "bytes",
    "parallel",
    "fixed",
    "device_tools",
    "console",
    "peripherals",
  ].map((k) => k + ".ll")) {
    const bus = ["flow.ll", "strip.ll", "peripherals.ll"].includes(f);
    if ((b !== "esp32c3" && bus) || (b.endsWith("6") && !["blink.ll", "async.ll", "stress.ll"].includes(f)))
      continue;
    const profile = b + (bus ? "-adc" : "");
    const board = JSON.parse(fs.readFileSync(new URL("../site/" + profile + ".json", import.meta.url)));
    const rom = fs.readFileSync(new URL("../site/" + profile + ".rom", import.meta.url));
    try {
      const ir = fs.readFileSync(new URL(f, temp), "utf-8"),
        app = assemble(ir, board);
      const image = await firmware(board, rom, app.bytes);
      fs.writeFileSync(new URL(b + "-" + f + ".bin", temp), image);
      console.log(b, f, app.bytes.length, Math.max(...Object.values(app.frames)));
    } catch (e) {
      console.error(b, f, e.message.slice(0, 112));
      process.exitCode = 1;
    }
  }
}
