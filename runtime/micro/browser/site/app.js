import { Wire } from "./wire.js";
import { decorate, diagram } from "./art.js";
const $ = (id) => document.getElementById(id),
  source = $("code"),
  select = $("board"),
  feed = $("log");
const names = {
  hello: ["初识 Candle", "code"],
  console: ["串口交互", "term"],
  async: ["异步计时", "clock"],
  flow: ["彩虹流水灯", "wave"],
  strip: ["单灯与追光", "sun"],
  device_tools: ["MCP 工具", "tools"],
  blink: ["GPIO 输出", "cpu"],
};
const initial = {
  source:
    'import embedded;\n\n/// 返回设备启动后的毫秒数。\n@register(timeout: 1500)\nint uptime() => millis();\n\n/// 计算从 1 到 n 的整数和。\n/// @param n 求和的上限\n@register(timeout: 1500)\nint sum(int n) {\n    int total = 0;\n    for (int i = 1; i <= n; i++) {\n        total += i;\n    }\n    return total;\n}\n\nvoid onStart() {\n    print("Hello, Candle Micro!");\n    print(f"sum(100) = {sum(100)}");\n}\n\nvoid onSerial(int key) {\n    if (key == 112) { print("pong"); }\n}\n',
  manifest: "",
};
const enc = new TextEncoder();
let samples,
  doc,
  which,
  tab = "",
  board,
  worker,
  artifact,
  busy = false,
  sim = false,
  port,
  reader,
  readJob,
  live = false,
  connectedCatalog,
  simCatalog,
  draftTimer,
  version = 0,
  watch,
  connecting = false;
const base = "micro-studio-1:";
const store = (k, v) => {
  try {
    localStorage.setItem(base + k, JSON.stringify(v));
    return true;
  } catch {
    return false;
  }
};
const load = (k) => {
  try {
    return JSON.parse(localStorage.getItem(base + k));
  } catch {
    return null;
  }
};
const msg = (e) => e.message || String(e);
function log(s, kind = "SYS", cls = "") {
  const row = document.createElement("div");
  row.className = cls;
  for (const [tag, x] of [
    ["time", new Date().toTimeString().slice(0, 8)],
    ["b", kind],
    ["span", s],
  ]) {
    const el = document.createElement(tag);
    el.textContent = x;
    row.append(el);
  }
  feed.append(row);
  if (feed.children.length > 800) feed.firstChild.remove();
  feed.scrollTop = feed.scrollHeight;
}
function error(e) {
  log(msg(e), "ERR", "bad");
  $("status").textContent = "请检查控制台";
}
function act(fn) {
  return async () => {
    try {
      await fn();
    } catch (e) {
      error(e);
    }
  };
}
function button(parent, label, icon, fn, active = false) {
  const b = document.createElement("button");
  if (icon) b.innerHTML = '<i data-i="' + icon + '"></i>';
  b.append(document.createTextNode(label));
  b.title = label;
  b.classList.toggle("active", active);
  b.onclick = act(fn);
  parent.append(b);
  return b;
}
function update() {
  const locked = !doc || !board || busy || connecting;
  for (const id of ["run", "build", "open", "folder"]) $(id).disabled = locked;
  select.disabled = !doc || busy || connecting;
  $("restore").hidden = !samples?.[which];
  $("restore").disabled = locked;
  $("flash").disabled = locked || !navigator.serial;
  $("flash").title = navigator.serial ? "编译并写入实板" : "请使用支持 Web Serial 的桌面版浏览器";
  $("connect").disabled = locked;
  $("connect").querySelector("span").textContent = live ? "断开串口" : "连接串口";
  $("connection").classList.toggle("live", live);
  $("connection").lastChild.textContent = live ? "串口已连接" : "未连接";
  $("binary").disabled = !artifact || busy;
  $("reset").disabled = locked || !live || select.value !== "esp32c3";
  $("target").textContent = sim ? "虚拟串口" : live ? "USB · 115200" : "本地";
  $("stop").disabled = $("pause").disabled = !sim;
  $("step").disabled = !sim || $("pause").textContent !== "继续";
  $("input").placeholder = sim ? "发送到仿真器" : live ? "发送到开发板" : "连接串口或启动仿真";
  for (const b of document.querySelectorAll("#samples button")) b.disabled = locked;
}
function download(name, data) {
  const link = document.createElement("a");
  link.href = URL.createObjectURL(new Blob([data]));
  link.download = name;
  link.click();
  setTimeout(() => URL.revokeObjectURL(link.href), 2000);
}
function save() {
  if (!which) return;
  const ok = store("doc:" + which, doc);
  $("persist").textContent = ok ? "已保存至本机" : "当前草稿未保存";
}
function invalidate() {
  version++;
  artifact = null;
  $("size").textContent = "待编译";
  $("payload").textContent = "—";
  $("bar").style.width = "0%";
  $("binary").disabled = true;
}
function escape(s) {
  return s.replaceAll("&", "&amp;").replaceAll("<", "&lt;").replaceAll(">", "&gt;");
}
function render() {
  const s = source.value;
  const token =
    /(\/\/[^\n]*|#[^\n]*|\/\*[\s\S]*?\*\/)|(f?"(?:\\.|[^"\\\n])*"|'[^'\n]*')|(@\w+)|(\b(?:import|return|for|when|if|else|final|class|static|this|true|false|async|await|parallel|signal|section|throw|break|continue|void|export)\b)|(\b(?:int|double|bool|[A-Z]\w*)\b)|(\b[0-9]+(?:\.[0-9]+)?\b)|(\b\w+(?=\s*\())/g;
  let html = "",
    end = 0;
  for (const m of s.matchAll(token)) {
    const kind = ["cm", "str", "dec", "kw", "ty", "num", "fn"][m.slice(1).findIndex(Boolean)];
    html += escape(s.slice(end, m.index)) + '<span class="' + kind + '">' + escape(m[0]) + "</span>";
    end = m.index + m[0].length;
  }
  $("paint").innerHTML = html + escape(s.slice(end)) + "\n";
  $("nums").textContent = s
    .split("\n")
    .map((_, i) => i + 1)
    .join("\n");
  cursor();
  scroll();
}
function cursor() {
  const lines = source.value.slice(0, source.selectionStart).split("\n");
  $("caret").textContent = "Ln " + lines.length + "   Col " + (lines.at(-1).length + 1);
}
function scroll() {
  const paint = $("paint");
  paint.style.width = source.clientWidth + "px";
  paint.style.height = source.clientHeight + "px";
  paint.scrollTop = $("nums").scrollTop = source.scrollTop;
  paint.scrollLeft = source.scrollLeft;
}
function showTab(name) {
  tab = name;
  source.value = doc[name] ?? doc.files?.[name] ?? "";
  source.setSelectionRange(0, 0);
  source.scrollTop = source.scrollLeft = 0;
  $("skillTab").classList.toggle("active", name === "manifest");
  $("sourceTab").classList.toggle("active", name !== "manifest");
  $("sourceTab").lastChild.textContent =
    name === "manifest" || name === "source" ? "main.candle" : name.split("/").at(-1);
  $("files").replaceChildren();
  for (const [key, title] of Object.entries({
    source: "main.candle",
    manifest: "SKILL.md",
    ...Object.fromEntries(Object.keys(doc.files || {}).map((n) => [n, n])),
  })) {
    button($("files"), title, key === "manifest" ? "file" : "code", () => showTab(key), tab === key);
  }
  $("title").textContent = names[which]?.[0] || "我的项目";
  decorate();
  render();
}
function choose(key, next) {
  if (busy) return;
  if (which) save();
  stopSim();
  which = key;
  doc = next ?? load("doc:" + key) ?? { ...samples[key] };
  doc.files ??= {};
  for (const el of $("samples").children) el.classList.toggle("active", el.dataset.sample === key);
  store("last", key);
  invalidate();
  showTab("source");
  save();
  update();
}
function edit() {
  if (tab === "source" || tab === "manifest") doc[tab] = source.value;
  else doc.files[tab] = source.value;
  invalidate();
  render();
  clearTimeout(draftTimer);
  draftTimer = setTimeout(save, 250);
  $("status").textContent = sim ? "仿真中 · 修改后请重新运行" : "已修改";
}
async function configure() {
  const id = select.value;
  board = null;
  stopSim();
  invalidate();
  const res = await fetch("./" + id + ".json");
  if (!res.ok) throw Error("开发板配置加载失败");
  const config = (await res.json()).cfg;
  if (id !== select.value) return;
  board = config;
  store("board", id);
  $("model").textContent = select.selectedOptions[0].textContent;
  $("pcb").innerHTML = diagram(config.arch === "arm");
  $("arch").textContent = config.arch === "arm" ? "ARM · Cortex-M3" : "RISC-V · RV32IMC";
  $("platform").textContent =
    (config.os === "freertos" ? "FreeRTOS" : "Bare metal") +
    " · " +
    (config.flash >= 1048576 ? config.flash / 1048576 + " MB" : config.flash / 1024 + " KB");
  $("memory").textContent = config.pool / 1024 + " KiB";
  $("info").textContent = "支持 " + config.peripherals.join(" · ").toUpperCase();
  connectedCatalog = null;
  showTools();
  update();
}
const toKiB = (n) => (n / 1024).toFixed(1) + " KiB";
function stopSim() {
  if (worker) worker.terminate();
  worker = null;
  clearTimeout(watch);
  sim = false;
  simWire.close();
  simCatalog = null;
  $("pixels").hidden = true;
  $("pin").textContent = "";
  $("pause").textContent = "暂停";
  $("simstate").textContent = "停止";
  $("inspect").textContent = "在浏览器内执行目标机器码";
  showTools();
  update();
}
function simView(m) {
  if (m.out) simWire.receive(m.out);
  if (m.pc) {
    $("simstate").textContent = m.paused ? "已暂停" : "运行中";
    $("inspect").textContent =
      "PC  0x" +
      m.pc +
      "   ·   " +
      m.cycles.toLocaleString() +
      " 步\n" +
      (m.fn || "entry") +
      "\n栈 " +
      m.stack +
      " B    池峰值 " +
      m.used +
      " B";
  }
  if (m.pixels) {
    const box = $("pixels"),
      n = Math.min(120, m.pixels.length / 3);
    box.hidden = false;
    if (box.childElementCount !== n) box.innerHTML = "<span></span>".repeat(n);
    for (let i = 0; i < n; i++) {
      const [g, r, b] = m.pixels.subarray(i * 3, i * 3 + 3);
      const el = box.children[i],
        color = "rgb(" + [r, g, b].map((c) => Math.round(Math.sqrt(c / 255) * 255)).join(",") + ")";
      el.style.background = r || g || b ? color : "";
      el.style.boxShadow = r || g || b ? "0 0 7px " + color : "none";
    }
    $("pin").textContent = "GPIO " + m.pin + "  ·  " + m.pixels.length / 3 + " LEDs";
  } else if (m.pin !== undefined)
    $("pin").textContent = "GPIO " + m.pin + "  ·  " + (m.high ? "HIGH" : "LOW");
  if (m.done !== undefined) {
    log("程序退出 · " + m.done, "SIM", m.done === 0 ? "good" : "bad");
    sim = false;
    $("status").textContent = "仿真结束";
    $("simstate").textContent = "已退出";
    update();
    showTools();
  }
}
async function build(start = false) {
  if (busy) throw Error("任务进行中");
  stopSim();
  save();
  busy = true;
  update();
  const rev = version,
    board = select.value;
  $("status").textContent = "正在编译…";
  log("编译 " + board + " / main.candle", "CC");
  try {
    const result = await new Promise((resolve, reject) => {
      worker = new Worker("./worker.js", { type: "module" });
      watch = setTimeout(() => reject(Error("编译超时")), 45000);
      const fail = (e) => {
        if (busy) reject(e);
        else {
          stopSim();
          error(e);
        }
      };
      worker.onerror = (e) => fail(Error(e.message || "编译线程未能加载，请检查静态资源"));
      worker.onmessage = ({ data: m }) => {
        if (m.error) fail(Error(m.error));
        else if (m.build) resolve(m.build);
        else simView(m);
      };
      worker.postMessage({ ...doc, board, action: "build" });
    });
    clearTimeout(watch);
    if (rev !== version) throw Error("代码已更改，请重新编译");
    artifact = result;
    $("size").textContent = toKiB(result.binary.length);
    $("payload").textContent = toKiB(result.bytes);
    $("bar").style.width = Math.min(100, result.binary.length / thisBoardLimit()) + "%";
    log(
      result.functions +
        " 个函数 · " +
        result.binary.length.toLocaleString() +
        " B · " +
        result.ms.toFixed(0) +
        " ms",
      "OK",
      "good",
    );
    $("status").textContent = "编译通过";
    if (start) {
      sim = true;
      simCatalog = result.catalog;
      showTools();
      $("status").textContent = "仿真中";
      $("simstate").textContent = "正在启动";
      log("指令仿真已启动，串口输入将发送到虚拟设备", "SIM");
      worker.postMessage({ action: "run" });
    } else if (live) {
      connectedCatalog = result.catalog;
      showTools();
    }
    return result;
  } catch (e) {
    stopSim();
    artifact = null;
    const match = msg(e).match(/project\/main\.candle:(\d+):(\d+)/);
    if (match) {
      showTab("source");
      const lines = source.value.split("\n"),
        ln = Number(match[1]) - 1;
      const at = lines.slice(0, ln).reduce((n, s) => n + s.length + 1, 0);
      source.focus();
      source.setSelectionRange(at, at + lines[ln]?.length);
      source.scrollTop = Math.max(0, (ln - 3) * 25);
      cursor();
    }
    throw e;
  } finally {
    busy = false;
    update();
  }
}
function thisBoardLimit() {
  return (board.arch === "arm" ? board.flash : 1048576) / 100;
}
const simWire = new Wire(
  (bytes) => worker.postMessage({ bytes }),
  (s) => log(s, "SIM", "rx"),
);
const usbWire = new Wire(
  async (bytes) => {
    if (!live || !port?.writable) throw Error("串口未连接");
    const writer = port.writable.getWriter();
    try {
      await writer.write(bytes);
    } finally {
      writer.releaseLock();
    }
  },
  (s) => log(s, "RX", "rx"),
);
function wire() {
  if (sim) return simWire;
  if (live) return usbWire;
  throw Error("请先启动仿真或连接串口");
}
function catalog() {
  return sim ? simCatalog : live ? connectedCatalog : null;
}
async function invoke(name, args) {
  const cat = catalog();
  if (!cat) throw Error("请先编译对应的工具源码");
  log(name + " → " + JSON.stringify(args), "MCP");
  const result = await wire().call(cat, name, args);
  log(name + " ← " + JSON.stringify(result), "OUT", "good");
}
function showTools() {
  const cat = catalog(),
    tools = Object.values(cat?.tools || {}).map((t) => t.tool),
    menu = $("tool");
  $("hint").hidden = !!tools.length;
  $("toolUI").hidden = !tools.length;
  $("count").textContent = tools.length ? (sim ? "SIM" : "USB") + " · " + tools.length : "";
  if (!tools.length) return;
  const prev = menu.value;
  menu.replaceChildren();
  $("actions").replaceChildren();
  for (const t of tools) menu.add(new Option(t.name, t.name));
  for (const [key, label] of [
    ["flow", "流水"],
    ["freeze", "定格"],
    ["blackout", "熄灯"],
    ["metrics", "性能"],
    ["pulse", "单灯"],
    ["chase", "追光"],
  ]) {
    if (tools.some((t) => t.name === key && t.inputSchema.required.length === 0))
      button($("actions"), label, null, () => invoke(key, {}));
  }
  menu.onchange = () => {
    const t = tools.find((t) => t.name === menu.value);
    const sample = (s) =>
      s.default ??
      { integer: 10, number: 1, string: "Candle", boolean: true, array: [] }[s.type] ??
      Object.fromEntries(Object.entries(s.properties || {}).map(([k, v]) => [k, sample(v)]));
    $("params").value = JSON.stringify(sample(t.inputSchema));
    $("desc").textContent = t.description;
  };
  menu.value = [prev, "metrics", "status", "sum", tools[0].name].find((k) =>
    tools.some((t) => t.name === k),
  );
  menu.onchange();
}
async function selectPort() {
  if (!navigator.serial)
    throw Error("请使用支持 Web Serial 的 Chrome 或 Edge，通过 HTTPS 或 localhost 打开。");
  return navigator.serial.requestPort();
}
async function attach(p) {
  const decoder = new TextDecoder();
  await p.open({ baudRate: 115200, bufferSize: 65536 });
  port = p;
  live = true;
  connectedCatalog = artifact?.catalog ?? load("catalog:" + select.value);
  update();
  showTools();
  log("USB 串口已连接 · 115200 8N1", "USB", "good");
  readJob = (async () => {
    const r = (reader = p.readable.getReader());
    try {
      while (live) {
        const { done, value } = await r.read();
        if (done) break;
        if (value) usbWire.receive(decoder.decode(value, { stream: true }));
      }
    } catch (e) {
      if (live) error(e);
    } finally {
      r.releaseLock();
      if (reader === r) {
        reader = null;
        live = false;
        await p.close().catch(() => {});
        usbWire.close();
        update();
        showTools();
      }
    }
  })();
}
async function detach() {
  live = false;
  if (reader) await reader.cancel().catch(() => {});
  await readJob;
  usbWire.close();
  update();
  showTools();
}
async function flash() {
  if (busy || connecting) return;
  const p = live ? port : await selectPort();
  const target = select.value,
    esp = target === "esp32c3";
  const result = await build(false);
  const question = esp
    ? "将替换已连接 ESP32-C3 的应用固件。确认已备份、接线及引脚配置正确？"
    : "请确认 USART1、BOOT0 和复位状态。将擦除目标应用占用的 Flash 页，已有程序会被覆盖。继续？";
  if (!confirm(question)) return;
  busy = true;
  source.readOnly = true;
  update();
  let success = false;
  try {
    await detach();
    const adapter = await import("./flash.js");
    const say = (s) => log(s, "USB"),
      progress = (n) => ($("status").textContent = "正在烧录 " + n + "%");
    $("status").textContent = "检测芯片…";
    log("检测 " + target + "，请勿拔出设备", "USB");
    if (esp)
      await adapter.esp(p, result.binary, say, progress, () =>
        confirm("检测到空白存储区。确认这是全新的 ESP32-C3，允许同时写入引导程序和分区表？"),
      );
    else await adapter.stm(p, target, result.binary, say, progress);
    success = true;
    store("catalog:" + target, result.catalog);
    $("status").textContent = "烧录成功";
    log("固件校验通过", "OK", "good");
  } finally {
    if (success) {
      try {
        await attach(p);
        connectedCatalog = result.catalog;
        showTools();
        if (esp) await reset();
      } catch (e) {
        log("已完成写入。请重新连接串口 · " + msg(e), "USB", "bad");
      }
    }
    busy = false;
    source.readOnly = false;
    update();
  }
}
async function reset() {
  if (!live || select.value !== "esp32c3") throw Error("当前无法复位");
  await port.setSignals({ dataTerminalReady: false, requestToSend: true });
  await new Promise((r) => setTimeout(r, 100));
  await port.setSignals({ requestToSend: false });
  log("已复位", "USB");
}
async function init() {
  decorate();
  update();
  samples = { hello: initial, ...(await (await fetch("./examples.json")).json()) };
  for (const [k, [label, ico]] of Object.entries(names))
    button($("samples"), label, ico, () => choose(k)).dataset.sample = k;
  const previous = load("last");
  if (load("board")) select.value = load("board");
  await configure();
  choose(samples[previous] || (previous === "project" && load("doc:project")) ? previous : "hello");
  document.querySelector("main").inert = false;
  $("status").textContent = "就绪";
  log("本机编译就绪 · Ctrl + Enter 编译，点击仿真即可运行。", "SYS", "good");
  if (!navigator.serial) log("此浏览器可编译和仿真。实板连接需要桌面 Chrome 或 Edge 及 HTTPS。", "USB");
}
select.onchange = act(configure);
source.oninput = edit;
source.onclick = source.onkeyup = cursor;
source.onscroll = scroll;
source.onkeydown = (e) => {
  if (e.key === "Tab" && !source.readOnly) {
    e.preventDefault();
    source.setRangeText("    ", source.selectionStart, source.selectionEnd, "end");
    edit();
  }
};
window.onkeydown = (e) => {
  if ((e.ctrlKey || e.metaKey) && e.key === "Enter") {
    e.preventDefault();
    $("build").click();
  }
};
window.addEventListener("resize", scroll);
window.addEventListener("pagehide", save);
$("sourceTab").onclick = () => showTab("source");
$("skillTab").onclick = () => showTab("manifest");
$("build").onclick = act(() => build());
$("run").onclick = act(() => build(true));
$("flash").onclick = act(flash);
$("pause").onclick = () => {
  const pause = $("pause").textContent === "暂停";
  worker.postMessage({ pause });
  $("pause").textContent = pause ? "继续" : "暂停";
  update();
};
$("step").onclick = () => worker.postMessage({ step: true });
$("stop").onclick = () => {
  stopSim();
  $("status").textContent = "就绪";
};
$("connect").onclick = act(async () => {
  if (connecting) return;
  connecting = true;
  update();
  try {
    stopSim();
    if (live) {
      await detach();
      port = null;
      log("已断开串口", "USB");
    } else await attach(await selectPort());
  } finally {
    connecting = false;
    update();
  }
});
$("send").onsubmit = async (e) => {
  e.preventDefault();
  try {
    const s = $("input").value,
      end = $("end").value;
    if (!s) return;
    if (wire().pending) throw Error("工具调用中，请稍后发送");
    let data;
    if (end === "HEX") {
      const hex = s.replaceAll(/\s/g, "");
      if (!/^(?:[0-9a-fA-F]{2})+$/.test(hex)) throw Error("请输入完整的十六进制字节");
      data = Uint8Array.from(hex.match(/../g), (x) => parseInt(x, 16));
    } else data = enc.encode(s + ({ LF: "\n", CRLF: "\r\n" }[end] || ""));
    if (data.length > 1024) throw Error("最多发送 1024 字节");
    await wire().write(data);
    log(s, "TX");
    $("input").value = "";
  } catch (e) {
    error(e);
  }
};
$("reset").onclick = act(reset);
$("clear").onclick = () => feed.replaceChildren();
$("binary").onclick = () => artifact && download(select.value + "-app.bin", artifact.binary);
$("save").onclick = () =>
  download(
    tab === "source" ? "main.candle" : tab === "manifest" ? "SKILL.md" : tab.split("/").at(-1),
    source.value,
  );
$("export").onclick = () =>
  download(
    "candle.log",
    [...feed.children].map((e) => [...e.children].map((n) => n.textContent).join("  ")).join("\n"),
  );
$("invoke").onclick = act(() => invoke($("tool").value, JSON.parse($("params").value)));
$("guide").onclick = () => $("manual").showModal();
$("restore").onclick = () => {
  if (samples[which] && confirm("用原始示例覆盖此示例的本地草稿？")) {
    choose(which, structuredClone(samples[which]));
    $("status").textContent = "已恢复示例";
  }
};
$("open").onclick = () => $("file").click();
$("folder").onclick = () => $("directory").click();
for (const id of ["file", "directory"])
  $(id).onchange = act(async () => {
    const list = [...$(id).files].filter((f) => f.name === "SKILL.md" || f.name.endsWith(".candle"));
    $(id).value = "";
    if (!list.length) return;
    if (list.reduce((n, f) => n + f.size, 0) > 12e6) throw Error("请选择小于 12 MB 的源码项目");
    const next = { source: "", manifest: "", files: {} };
    if (id === "file" && list[0].name === "SKILL.md") {
      doc.manifest = await list[0].text();
      invalidate();
      save();
      showTab("manifest");
      return;
    }
    for (const f of list) {
      const name = id === "file" ? "main.candle" : f.webkitRelativePath.split("/").slice(1).join("/");
      if (name === "main.candle") next.source = await f.text();
      else if (name === "SKILL.md") next.manifest = await f.text();
      else if (name.endsWith(".candle") || /^pkgs\/[\w-]+\/SKILL\.md$/.test(name))
        next.files[name] = await f.text();
    }
    if (!next.source) throw Error("项目根目录中未找到 main.candle");
    choose("project", next);
    log("已导入项目 · " + (Object.keys(next.files).length + 1) + " 个模块");
  });
init().catch(error);
