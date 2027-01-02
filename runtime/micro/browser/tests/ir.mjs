import { compiler } from "../site/frontend.js";
import fs from "node:fs";
const read = (x) => fs.readFileSync(new URL(x, import.meta.url));
const comp = await compiler(read("../site/compiler.wasm"), JSON.parse(read("../site/sdk.json")));
const ex = JSON.parse(read("../site/examples.json"));
for (const name of ["fixed", "bytes", "stress", "parallel", "peripherals"])
  ex[name] = { source: read("../../tests/" + name + ".candle").toString() };
for (const [key, { source }] of Object.entries(ex)) {
  const result = comp({ source });
  console.log(key, result.ir.length, result.catalog?.tag);
  fs.writeFileSync(new URL("../../.local/" + key + ".ll", import.meta.url), result.ir);
  if (key === "device_tools")
    fs.writeFileSync(new URL("../../.local/wasm-tag.txt", import.meta.url), String(result.catalog.tag));
}
