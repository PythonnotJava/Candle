import { load as yaml } from "js-yaml";
import satisfies from "semver/functions/satisfies.js";
import { compiler } from "./site/frontend.js";
import { assemble, firmware } from "./site/link.js";
import { simulate } from "./site/sim.js";
const cache = new Map();
async function read(path, json = false) {
  if (!cache.has(path))
    cache.set(
      path,
      fetch("./" + path).then((r) => {
        if (!r.ok) throw Error("缺少站点资源 " + path);
        return json ? r.json() : r.arrayBuffer();
      }),
    );
  return cache.get(path);
}
let compiled, control;
function validate(doc, board) {
  if (!doc.trim()) return {};
  const front = doc.replaceAll("\r", "").match(/^---\s*\n([\s\S]*?)\n---\s*(?:\n|$)/);
  if (!front) throw Error("SKILL.md 缺少 YAML 前置声明");
  const data = yaml(front[1]),
    meta = data?.metadata;
  if (!data?.name || !data.description || meta?.format !== "1" || !meta.package || !meta.sdk)
    throw Error("请完整填写 SKILL.md 的 name、description、metadata.format、package、sdk");
  if (!satisfies("0.1.3", String(meta.sdk))) throw Error("当前 Candle SDK 0.1.3 不满足 " + meta.sdk);
  if (meta.target?.length && !meta.target.includes("embedded"))
    throw Error("SKILL.md 不支持 embedded 目标");
  const info = meta.embedded || {},
    cfg = board.cfg;
  for (const [k, v] of Object.entries({
    architectures: cfg.arch,
    boards: cfg.id,
    board: cfg.id,
    os: cfg.os,
    framework: cfg.platform,
  })) {
    if (info[k] && ![info[k]].flat().includes(v)) throw Error("当前目标不满足 " + k + " · " + v);
  }
  for (const key of [...(info.peripherals || []), ...(info.features || [])])
    if (!cfg.peripherals.includes(key)) throw Error("目标缺少外设 " + key);
  for (const [k, v] of Object.entries(info.runtime || {}))
    if (k in cfg && v > cfg[k]) throw Error(k + " 要求超过当前运行时模板");
  if (info.profile === "bare" || info.runtime?.gc === false || info.runtime?.async === false)
    throw Error("当前网页模板使用托管内存和异步运行时，请使用桌面工具构建受限配置");
  if (meta.mcp && meta.mcp.entry !== "main.candle") throw Error("浏览器项目的 MCP 入口须为 main.candle");
  return meta;
}
// Resolve only packages included in the user's virtual workspace. A path is
// always relative to that workspace and can never trigger a fetch.
function dependencies(main, manifests, project, board) {
  const solved = new Map(),
    visiting = new Set();
  function visit(parent) {
    for (const [name, spec] of Object.entries(parent.dependencies || {})) {
      if (!/^[A-Za-z_]\w*$/.test(name) || typeof spec !== "string") throw Error("无效的依赖声明 " + name);
      const key = "pkgs/" + name;
      if (visiting.has(name)) throw Error("循环依赖 " + name);
      let meta = solved.get(name);
      if (!meta) {
        const builtin =
          name === "device_tools" &&
          !manifests.has(name) &&
          !project["sdk/" + key + "/lib/" + name + ".candle"];
        if (builtin) meta = { package: name, version: "0.1.0" };
        else {
          if (!manifests.has(name) || !project["sdk/" + key + "/lib/" + name + ".candle"])
            throw Error("缺少本地依赖 " + name + "，请导入含 " + key + "/SKILL.md 和 lib 的目录");
          meta = validate(manifests.get(name), board);
          if (meta.package !== name || !meta.version) throw Error(key + " 的包名或版本无效");
        }
        visiting.add(name);
        visit(meta);
        visiting.delete(name);
        solved.set(name, meta);
      }
      if (/^(?:git:|https?:)/i.test(spec)) throw Error("网页不下载远程包，请导入本地依赖 " + name);
      if (
        !["any", "^any", "../" + name, "./" + key, key].includes(spec) &&
        !satisfies(String(meta.version), spec)
      )
        throw Error(name + " " + meta.version + " 不满足 " + spec);
    }
  }
  visit(main);
  return solved;
}
async function build(req) {
  const start = performance.now();
  if (!["esp32c3", "stm32f103c6", "stm32f103c8"].includes(req.board)) throw Error("无效目标");
  const [sdk, wasm, initial] = await Promise.all([
    read("sdk.json", true),
    read("compiler.wasm"),
    read(req.board + ".json", true),
  ]);
  const project = {};
  const manifests = new Map();
  for (const [name, text] of Object.entries(req.files || {})) {
    const manifest = name.match(/^pkgs\/(\w+)\/SKILL\.md$/);
    if (manifest) {
      manifests.set(manifest[1], text);
      continue;
    }
    if (!/^[\p{L}\w./-]+\.candle$/u.test(name) || name.includes("..") || name.startsWith("/"))
      throw Error("无效模块路径 " + name);
    project[(name.startsWith("pkgs/") ? "sdk/" : "project/") + name] = text;
  }
  const meta = validate(req.manifest, initial);
  const packages = dependencies(meta, manifests, project, initial);
  const compile = await compiler(wasm, sdk);
  const { ir, catalog, modules } = compile({
    arch: initial.cfg.arch,
    source: req.source,
    files: project,
    mcp: !!meta.mcp,
  });
  for (const mod of modules) {
    if (mod.startsWith("sdk/pkgs/")) {
      const name = mod.split("/")[2];
      if (!packages.has(name)) throw Error("请在 SKILL.md 中声明依赖 " + name);
    }
  }
  const needsBus = /\bcall \w+ @cm_(pixel_|adc|i2c_|spi_)/.test(ir);
  const id = req.board + (initial.cfg.arch === "riscv32" && needsBus ? "-adc" : "");
  const board = await read(id + ".json", true);
  if (needsBus && board.cfg.arch === "arm")
    throw Error("当前 STM32 模板未提供灯带、ADC、I²C 和 SPI 驱动。");
  if (board.cfg.id === "stm32f103c6" && catalog)
    throw Error("C6 精简模板没有 MCP 运行时，请选择 C8 或 ESP32-C3。");
  const code = assemble(ir, board);
  const binary = await firmware(board, new Uint8Array(await read(id + ".rom")), code.bytes);
  compiled = { code, board };
  return {
    catalog,
    ms: performance.now() - start,
    bytes: code.bytes.length,
    capacity: board.capacity,
    binary,
    functions: Object.keys(code.frames).length,
    modules: modules.length,
    stack: Math.max(...Object.values(code.frames)),
    pool: board.cfg.pool,
  };
}
self.onmessage = async ({ data }) => {
  try {
    if (data.action === "build") {
      compiled = null;
      postMessage({ build: await build(data) });
    } else if (data.action === "run" && compiled)
      await simulate(
        compiled.board,
        compiled.code,
        (m) => postMessage(m),
        (f) => (control = f),
      );
    else control?.(data);
  } catch (e) {
    postMessage({ error: String(e.message || e) });
  }
};
