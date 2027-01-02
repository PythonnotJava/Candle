import { build } from "esbuild";
import fs from "node:fs";
import { fileURLToPath } from "node:url";
process.chdir(fileURLToPath(new URL(".", import.meta.url)));
for (const name of ["worker", "flash"])
  await build({
    absWorkingDir: process.cwd(),
    entryPoints: [name + ".js"],
    bundle: true,
    platform: "browser",
    format: "esm",
    target: "es2022",
    minify: true,
    legalComments: "inline",
    outfile: "site/" + name + ".js",
  });
let licenses = "";
for (const pkg of [
  "@espressif/esptool-js",
  "esp-flasher-stub",
  "pako",
  "atob-lite",
  "js-yaml",
  "semver",
  "argparse",
]) {
  const path = "node_modules/" + pkg + "/";
  const meta = JSON.parse(fs.readFileSync(path + "package.json"));
  const file = fs.readdirSync(path).find((x) => /^licen[cs]e(\.|$)/i.test(x));
  licenses +=
    "\n\n" +
    pkg +
    " " +
    meta.version +
    " · " +
    meta.license +
    "\n" +
    (file ? fs.readFileSync(path + file, "utf8") : JSON.stringify(meta.repository));
}
licenses += "\n\nEspressif ESP-IDF v5.4.2\n" + fs.readFileSync("../.local/esp-idf-v5.4.2/LICENSE", "utf8");
fs.writeFileSync("site/NOTICE.txt", licenses);
