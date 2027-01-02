from driver import *

PIO = Path.home() / ".platformio/packages"


def build(c):
    cfg = c.cfg
    base = ROOT / "platforms/cortex-m"
    gcc = (
        shutil.which("arm-none-eabi-gcc")
        or PIO / "toolchain-gccarmnoneeabi/bin/arm-none-eabi-gcc.exe"
    )
    layout = (base / "layout.ld").read_text()
    for key in ("ram", "flash", "ram_base", "flash_base", "stack"):
        layout = layout.replace("@" + key.upper() + "@", str(cfg[key]))
    link = c.out / "memory.ld"
    link.write_text(layout)
    flags = [
        *cfg["flags"],
        "-Os",
        "-ffunction-sections",
        "-fdata-sections",
        "-ffreestanding",
        "-fno-unwind-tables",
        "-DCM_CLOCK_HZ=" + str(cfg["clock"]),
        "-DCM_BAUD=" + str(cfg["baud"]),
        "-DCM_POOL=" + str(cfg["pool"]),
        "-DCM_GPIO_PORTS=" + str(cfg["gpio_ports"]),
        "-DCM_IRQS=" + str(cfg["irqs"]),
        "-DCM_ROOTS=" + str(cfg["roots"]),
    ]
    elf = c.out / "firmware.elf"
    run(
        [
            gcc,
            *flags,
            "-I",
            ROOT / "runtime",
            base / "startup.c",
            base / (cfg["target"] + ".c"),
            *list((ROOT / "runtime").glob("*.c")),
            c.out / "candle_app.o",
            "-T",
            link,
            "-nostartfiles",
            "--specs=nano.specs",
            "--specs=nosys.specs",
            "-Wl,--gc-sections,-Map=" + str(c.out / "firmware.map"),
            "-lm",
            "-o",
            elf,
        ],
        quiet=True,
    )
    for kind, ext in [("binary", "bin"), ("ihex", "hex")]:
        run(["llvm-objcopy", "-O", kind, elf, elf.with_suffix("." + ext)])
    log(run(["llvm-size", elf], quiet=True).strip())


def flash(c, device, full):
    ocd = shutil.which("openocd") or PIO / "tool-openocd/bin/openocd.exe"
    cmd = [ocd]
    if isinstance(ocd, Path):
        cmd += ["-s", PIO / "tool-openocd/openocd/scripts"]
    run(
        [
            *cmd,
            "-f",
            "interface/stlink.cfg",
            "-f",
            "target/" + c.cfg["openocd"] + ".cfg",
            "-c",
            "program firmware.elf verify reset exit",
        ],
        cwd=c.out,
    )


def simulate(c, timeout):
    """Execute the linked Thumb image. Only timer and USART are modeled."""
    from unicorn import (
        Uc,
        UC_ARCH_ARM,
        UC_MODE_THUMB,
        UC_MODE_MCLASS,
        UC_HOOK_MEM_WRITE,
        UC_PROT_READ,
        UC_PROT_EXEC,
        UC_PROT_WRITE,
    )
    from unicorn.arm_const import UC_ARM_REG_SP, UC_ARM_REG_PC
    from unicorn import UC_HOOK_MEM_READ
    from bridge import probe
    import struct

    cfg = c.cfg
    fw = (c.out / "firmware.bin").read_bytes()
    ram = int(cfg["ram_base"], 0)
    flash = int(cfg["flash_base"], 0)
    registers = cfg["emulator_registers"]
    tx = int(registers["data"], 0)
    m = Uc(UC_ARCH_ARM, UC_MODE_THUMB | UC_MODE_MCLASS)
    m.mem_map(flash, cfg["flash"], UC_PROT_READ | UC_PROT_EXEC)
    m.mem_map(ram, (cfg["ram"] + 4095) & ~4095, UC_PROT_READ | UC_PROT_WRITE)
    m.mem_map(0x40000000, 0x30000)
    m.mem_map(0xE000E000, 4096)
    m.mem_write(flash, fw)
    m.mem_write(int(registers["status"], 0), struct.pack("<I", 128))
    packet, expected = probe(json.loads((c.out / "app.json").read_text()).get("mcp"))
    if packet:
        from collections import deque

        rx = deque(packet)
        status = int(registers["status"], 0)

        def uart_read(uc, access, address, size, value, ctx):
            v = (
                (160 if rx else 128)
                if address == status
                else (rx.popleft() if rx else 0)
            )
            uc.mem_write(address, struct.pack("<I", v))

        m.hook_add(UC_HOOK_MEM_READ, uart_read, begin=status, end=tx)
    stack, pc = struct.unpack_from("<II", fw)
    if stack != ram + cfg["ram"] or not pc & 1:
        raise ValueError("bad vector table")
    m.reg_write(UC_ARM_REG_SP, stack)
    buf = bytearray()

    def transmit(uc, access, address, size, value, ctx):
        buf.append(value & 255)
        if value == 10:
            log(buf.decode("utf-8", "replace").strip())
            if (
                b"Candle Micro exit " in buf
                or b"Candle panic:" in buf
                or (expected and buf.strip() == expected)
            ):
                uc.emu_stop()
            else:
                buf.clear()

    m.hook_add(UC_HOOK_MEM_WRITE, transmit, begin=tx, end=tx)
    symbols = run(["llvm-nm", c.out / "firmware.elf"], quiet=True)
    clock = int(re.search(r"([a-f0-9]+) b elapsed\b", symbols).group(1), 16)
    deadline = time.monotonic() + timeout
    simulated = 0
    while time.monotonic() < deadline:
        m.emu_start(pc | 1, 0, count=cfg["clock"] // 1000)
        if expected and buf.strip() == expected:
            log("MCP dispatch ready")
            return
        if b"Candle Micro exit 0" in buf:
            return
        if b"Candle Micro exit" in buf or b"Candle panic:" in buf:
            break
        simulated += 1000
        m.mem_write(clock, struct.pack("<Q", simulated))
        m.mem_write(0xE000E018, struct.pack("<I", cfg["clock"] // 1000 - 1))
        pc = m.reg_read(UC_ARM_REG_PC)
    raise RuntimeError("Thumb execution failed or timed out")
