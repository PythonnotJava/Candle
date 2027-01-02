"""Independent Thumb firmware check. Wait for a complete UART line across tick boundaries."""

from collections import deque
import re, struct, time
from unicorn import (
    Uc,
    UC_ARCH_ARM,
    UC_MODE_THUMB,
    UC_MODE_MCLASS,
    UC_HOOK_MEM_WRITE,
    UC_HOOK_MEM_READ,
    UC_PROT_READ,
    UC_PROT_EXEC,
    UC_PROT_WRITE,
)
from unicorn.arm_const import UC_ARM_REG_SP, UC_ARM_REG_PC
from bridge import probe
from driver import run


def verify_arm(ctx, catalog):
    c = ctx.cfg
    image = (ctx.out / "firmware.bin").read_bytes()
    flash, ram = int(c["flash_base"], 0), int(c["ram_base"], 0)
    regs = c["emulator_registers"]
    sr, dr = int(regs["status"], 0), int(regs["data"], 0)
    sp, pc = struct.unpack_from("<II", image)
    assert sp == ram + c["ram"] and pc & 1 and flash < pc < flash + len(image)
    uc = Uc(UC_ARCH_ARM, UC_MODE_THUMB | UC_MODE_MCLASS)
    uc.mem_map(flash, c["flash"], UC_PROT_READ | UC_PROT_EXEC)
    uc.mem_map(ram, (c["ram"] + 4095) & ~4095, UC_PROT_READ | UC_PROT_WRITE)
    uc.mem_map(0x40000000, 0x30000)
    uc.mem_map(0xE000E000, 4096)
    uc.mem_write(flash, image)
    uc.reg_write(UC_ARM_REG_SP, sp)
    packet, expected = probe(catalog)
    pending = deque(packet or [])
    line = bytearray()
    complete = False

    def read(cpu, access, addr, size, value, _):
        if addr == sr:
            v = 160 if pending else 128
        elif addr == dr:
            v = pending.popleft() if pending else 0
        else:
            return
        cpu.mem_write(addr, struct.pack("<I", v))

    def write(cpu, access, addr, size, value, _):
        nonlocal complete
        line.append(value & 255)
        if value != 10:
            return
        output = bytes(line).strip()
        print(output.decode("utf8", "replace"))
        if output.startswith((b"Candle Micro exit ", b"Candle panic:")) or (
            expected and output == expected
        ):
            complete = True
            cpu.emu_stop()
        else:
            line.clear()

    uc.hook_add(UC_HOOK_MEM_READ, read, begin=sr, end=dr)
    uc.hook_add(UC_HOOK_MEM_WRITE, write, begin=dr, end=dr)
    symbols = run(["llvm-nm", ctx.out / "firmware.elf"], quiet=True)
    clock = int(re.search(r"([a-f0-9]+) b elapsed\b", symbols).group(1), 16)
    steps = c["clock"] // 1000
    deadline = time.monotonic() + 8
    elapsed = 0
    while not complete and time.monotonic() < deadline:
        uc.emu_start(pc | 1, 0, count=steps)
        pc = uc.reg_read(UC_ARM_REG_PC)
        elapsed += 1000
        uc.mem_write(clock, struct.pack("<Q", elapsed))
        uc.mem_write(0xE000E018, struct.pack("<I", steps - 1))
    assert complete and (
        line.strip() == expected if expected else line.strip() == b"Candle Micro exit 0"
    ), line
