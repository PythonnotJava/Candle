import { ESPLoader, Transport } from "@espressif/esptool-js";
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
const get = async (file) => {
  const r = await fetch("./" + file);
  if (!r.ok) throw Error(file);
  return new Uint8Array(await r.arrayBuffer());
};
export function layout(table, size) {
  if (table.byteLength < 3072 || !Number.isSafeInteger(size) || size <= 0) return false;
  const input = new DataView(table.buffer, table.byteOffset, table.byteLength);
  let factory = false;
  for (let i = 0; i < 3072; i += 32) {
    if (input.getUint16(i, true) !== 0x50aa) break;
    const type = table[i + 2],
      sub = table[i + 3],
      offset = input.getUint32(i + 4, true),
      length = input.getUint32(i + 8, true);
    if (
      !type &&
      !sub &&
      offset === 65536 &&
      length >= Math.ceil(size / 4096) * 4096 &&
      !(input.getUint32(i + 28, true) & 1)
    )
      factory = true;
    else if (
      !type ||
      (type === 1 && sub === 0) ||
      (offset < 65536 + Math.ceil(size / 4096) * 4096 && offset + length > 65536)
    )
      return false;
  }
  return factory;
}
export async function esp(port, image, log, progress, confirmBlank) {
  if (image[0] !== 0xe9 || image[12] !== 5 || image[13] !== 0) throw Error("ESP32-C3 镜像无效");
  const transport = new Transport(port, false);
  const terminal = {
    clean() {},
    write() {},
    writeLine(s) {
      if (/^(Chip is |Writing |Hash |Hard reset|Compressed )/.test(s)) log(s);
    },
  };
  const loader = new ESPLoader({ transport, baudrate: 460800, romBaudrate: 115200, terminal });
  try {
    await loader.main();
    if (loader.chip.CHIP_NAME !== "ESP32-C3") throw Error("连接的芯片与编译目标不符");
    const sec = await loader.getSecurityInfo();
    if (sec.parsedFlags.SECURE_BOOT_EN || sec.parsedFlags.SECURE_DOWNLOAD_ENABLE || sec.flashCryptCnt !== 0)
      throw Error("不支持安全启动、加密或受保护的设备");
    const size = await loader.detectFlashSize();
    if (!/^(4|8|16|32|64|128)MB$/.test(size || "")) throw Error("需要已确认的 4 MB 或更大 Flash");
    const table = await loader.readFlash(0x8000, 4096);
    const files = [];
    if (!layout(table, image.length)) {
      if (table.length !== 4096 || !table.every((v) => v === 255))
        throw Error("未找到匹配的 factory 分区，已取消写入");
      const area = await loader.readFlash(0, 65536 + Math.ceil(image.length / 4096) * 4096);
      if (
        area.length !== 65536 + Math.ceil(image.length / 4096) * 4096 ||
        !area.every((v) => v === 255) ||
        !confirmBlank()
      )
        throw Error("未确认空白芯片初始化");
      files.push(
        { address: 0, data: await get("esp32c3-boot.rom") },
        { address: 0x8000, data: await get("esp32c3-part.rom") },
      );
    } else log("分区已核对 · 保留引导程序、分区表及数据区");
    files.push({ address: 65536, data: image });
    await loader.writeFlash({
      fileArray: files,
      flashMode: "keep",
      flashFreq: "keep",
      flashSize: "keep",
      eraseAll: false,
      compress: true,
      reportProgress: (i, n, total) => progress(Math.round((100 * (i + n / total)) / files.length)),
    });
    log("写入校验通过 · 0x10000");
  } finally {
    if (loader.chip) await loader.after("hard_reset").catch(() => {});
    await transport.disconnect().catch(() => {});
    if (port.readable) await port.close().catch(() => {});
  }
}
// ST AN3155. Only page erase is allowed, and every written block is read back.
export async function stm(port, board, image, log, progress) {
  await port.open({ baudRate: 115200, parity: "even", dataBits: 8, stopBits: 1 });
  const reader = port.readable.getReader(),
    writer = port.writable.getWriter();
  let pending = [];
  const write = async (a) => writer.write(Uint8Array.from(a));
  async function take(n) {
    while (pending.length < n) {
      let timer;
      const result = await Promise.race([
        reader.read(),
        new Promise(
          (_, reject) =>
            (timer = setTimeout(() => reject(Error("ROM 超时，请检查 BOOT0、复位和串口接线")), 3500)),
        ),
      ]).finally(() => clearTimeout(timer));
      if (result.done) throw Error("串口已断开");
      pending.push(...result.value);
    }
    return pending.splice(0, n);
  }
  async function ack() {
    const [v] = await take(1);
    if (v !== 0x79) throw Error("ROM 拒绝操作 · 0x" + v.toString(16));
  }
  async function cmd(v) {
    await write([v, 255 ^ v]);
    await ack();
  }
  async function block(a) {
    await write([...a, a.reduce((b, x) => b ^ x, 0)]);
    await ack();
  }
  const addr = (n) => block([n >>> 24, (n >>> 16) & 255, (n >>> 8) & 255, n & 255]);
  async function read(a, n) {
    await cmd(17);
    await addr(a);
    await cmd(n - 1);
    return take(n);
  }
  const base = 0x08000000;
  try {
    await write([127]);
    await ack();
    await cmd(0);
    const list = await take(1 + (await take(1))[0]);
    await ack();
    const supported = list.slice(1);
    await cmd(2);
    const id = await take(1 + (await take(1))[0]);
    await ack();
    const chip = (id[0] << 8) | id[1],
      small = board.endsWith("6");
    if (chip !== (small ? 0x412 : 0x410)) throw Error("STM32 型号不匹配，停止写入");
    const cap = await read(0x1ffff7e0, 2);
    const size = (cap[0] + cap[1] * 256) * 1024;
    if (size !== (small ? 32768 : 65536) || image.length > size) throw Error("容量不符");
    if (![17, 49].every((x) => supported.includes(x))) throw Error("ROM 不支持写入及读回校验");
    const pages = Array.from({ length: Math.ceil(image.length / 1024) }, (_, i) => i);
    if (supported.includes(67)) {
      await cmd(67);
      await block([pages.length - 1, ...pages]);
    } else if (supported.includes(68)) {
      await cmd(68);
      await block([0, pages.length - 1, ...pages.flatMap((i) => [0, i])]);
    } else throw Error("ROM 不支持按页擦除");
    for (let i = 0; i < image.length; i += 256) {
      const data = Array.from(image.subarray(i, i + 256));
      while (data.length % 4) data.push(255);
      await cmd(49);
      await addr(base + i);
      await block([data.length - 1, ...data]);
      const check = await read(base + i, data.length);
      if (data.some((x, k) => x !== check[k])) throw Error("回读失败 · " + i);
      progress(Math.round((Math.min(i + data.length, image.length) * 100) / image.length));
    }
    log("STM32 回读通过。请将 BOOT0 置低并复位。");
    if (supported.includes(33)) {
      await cmd(33);
      await addr(base);
    }
  } finally {
    await reader.cancel().catch(() => {});
    reader.releaseLock();
    writer.releaseLock();
    await port.close().catch(() => {});
  }
}
