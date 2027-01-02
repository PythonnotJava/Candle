"""Maintainer only. Generate relocatable board images, not user programs."""

import sys, re, json, struct, os, shutil
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
sys.path.insert(0, str(ROOT))
from driver import Context, run, LOCAL, SDK
from adapters import cortex_m

SITE = HERE / "site"
SITE.mkdir(exist_ok=True)


def names(files):
    s = "\n".join(p.read_text("utf-8") for p in files)
    defs = set(
        re.findall(
            r"^(?:_Noreturn )?[a-zA-Z_0-9]+ \*{0,2}((?:candle_rt_|cm_|td_)\w+)\(",
            s,
            re.M,
        )
    )
    defs.update("candle_rt_math_" + x for x in re.findall(r"^FN\((\w+),", s, re.M))
    return defs - {
        "cm_code",
        "cm_write",
        "cm_wait",
        "cm_halt",
        "cm_clock",
        "cm_pin",
        "cm_alloc",
        "cm_panic",
        "cm_text_id",
        "cm_buffer",
        "cm_board_start",
    }


def board(name):
    ctx = Context(name)
    cfg = ctx.cfg
    rv = cfg["arch"] == "riscv32"
    ctx.out = ROOT / "build" / "pages" / name
    ctx.out.mkdir(parents=True, exist_ok=True)
    arm = ROOT / "platforms/cortex-m"
    files = [
        *sorted((ROOT / "runtime").glob("*.c")),
        *((ROOT / "platforms/esp-idf/main").glob("*.c") if rv else [arm / "stm32f1.c"]),
    ]
    exports = names(files) | {"cm_alu"}
    variant = name
    if rv and os.getenv("MICRO_ADC") == "1":
        variant += "-adc"
    elif rv:
        exports -= names([ROOT / "platforms/esp-idf/main/buses.c"])
    if not rv:
        exports = {
            n
            for n in exports
            if not n.startswith(
                ("candle_rt_math_", "td_fx_", "td_pack_", "td_sum_", "td_fill_")
            )
            and n
            not in (
                "candle_rt_print_double",
                "candle_rt_double_to_string",
                "candle_rt_std_format_double",
            )
        }
        if name.endswith("8"):
            exports.update(
                [
                    "td_fx_calc",
                    "td_fx_cast",
                    "td_fx_compare",
                    "td_fx_bits",
                    "td_fx_round",
                    "td_fx_float",
                    "td_fx_to_f",
                    "td_fx_from_f",
                ]
            )
    if name == "stm32f103c6":
        exports = {
            n
            for n in exports
            if not n.startswith(
                (
                    "td_",
                    "cm_rpc_",
                    "candle_rt_parallel",
                    "candle_rt_cell",
                    "candle_rt_closure",
                )
            )
        }
    space = 2048 if rv else 384
    cfg.update(
        pool=24576 if rv else 2048 if name.endswith("6") else 6144,
        roots=256 if rv else 96,
        stack=24576 if rv else 4096 if name.endswith("6") else 8192,
    )
    # The references allow --gc-sections to retain only the exposed API.
    table = (
        '.section .rodata.cm_exports,"a"\n.balign 4\n.global cm_exports\ncm_exports:\n'
        + "".join(".long " + s + "\n" for s in sorted(exports))
    )
    if rv:
        table += '.section .text.cm_code,"ax"\n.balign 16\n.global cm_code\ncm_code:\n.space 196608,0\n'
    else:
        table += '.section .user,"ax"\n.balign 4\n.thumb\n.global cm_code\n.thumb_func\ncm_code:\n.space 4,0\n'
    src = ctx.out / "link.c"
    src.write_text(
        (HERE / "hal/link.c").read_text() + "\n__asm__(" + json.dumps(table) + ");\n"
    )
    flags = [
        *cfg["flags"],
        "-Os",
        "-ffunction-sections",
        "-fdata-sections",
        "-DCM_GLOBALS=" + str(space),
        "-I",
        ROOT / "runtime",
    ]
    out = ctx.out / "candle_app.o"
    if rv:
        run(
            [
                LOCAL / "riscv32-esp-elf/bin/riscv32-esp-elf-gcc.exe",
                *flags,
                "-c",
                src,
                "-o",
                out,
            ]
        )
        ctx.call("build")
        elf = ctx.out / "candle_micro.elf"
        raw = (ctx.out / "candle_micro.bin").read_bytes()
    else:
        gcc = (
            shutil.which("arm-none-eabi-gcc")
            or cortex_m.PIO / "toolchain-gccarmnoneeabi/bin/arm-none-eabi-gcc.exe"
        )
        run([gcc, *flags, "-c", src, "-o", out])
        layout = (
            (arm / "layout.ld")
            .read_text()
            .replace("  ASSERT", "  .user : { KEEP(*(.user)) } >FLASH\n  ASSERT")
        )
        for k in ("ram", "flash", "ram_base", "flash_base", "stack"):
            layout = layout.replace("@" + k.upper() + "@", str(cfg[k]))
        link = ctx.out / "memory.ld"
        link.write_text(layout)
        elf = ctx.out / "firmware.elf"
        options = {
            "CM_POOL": cfg["pool"],
            "CM_ROOTS": cfg["roots"],
            "CM_CLOCK_HZ": cfg["clock"],
            "CM_BAUD": cfg["baud"],
            "CM_GPIO_PORTS": cfg["gpio_ports"],
            "CM_IRQS": cfg["irqs"],
        }
        run(
            [
                gcc,
                *flags,
                *["-D%s=%s" % item for item in options.items()],
                "-ffreestanding",
                arm / "startup.c",
                *files,
                out,
                "-T",
                link,
                "-nostartfiles",
                "--specs=nano.specs",
                "--specs=nosys.specs",
                "-Wl,--gc-sections",
                "-lm",
                "-o",
                elf,
            ]
        )
        run(["llvm-objcopy", "-O", "binary", elf, ctx.out / "firmware.bin"])
        raw = (ctx.out / "firmware.bin").read_bytes()
    symbols = {
        s: int(v, 16)
        for v, s in re.findall(
            r"^([\da-fA-F]+) [A-Za-z] (\S+)$", run(["llvm-nm", elf], quiet=True), re.M
        )
    }
    base = symbols["cm_code"] & ~1
    if rv:
        offset = 24
        segments = []
        slot = None
        for _ in range(raw[1]):
            addr, n = struct.unpack_from("<II", raw, offset)
            offset += 8
            segments.append([offset, n])
            if addr <= base and base + 196608 <= addr + n:
                slot = offset + base - addr
            offset += n
        assert slot and len(raw) == ((offset + 16) // 16) * 16 + 32 and raw[23] == 1
        capacity = 196608
    else:
        segments = []
        slot = base - int(cfg["flash_base"], 16)
        capacity = cfg["flash"] - slot
        assert len(raw) == slot + 4, (len(raw), slot)
    meta = dict(
        cfg=cfg,
        base=base,
        offset=slot,
        capacity=capacity,
        globals=symbols["cm_globals"],
        globalBytes=space,
        symbols={s: symbols[s] | int(not rv) for s in sorted(exports)},
        segments=segments,
    )
    (SITE / (variant + ".rom")).write_bytes(raw)
    (SITE / (variant + ".json")).write_text(json.dumps(meta, separators=(",", ":")))
    if rv:
        shutil.copy2(ctx.out / "bootloader/bootloader.bin", SITE / (name + "-boot.rom"))
        shutil.copy2(
            ctx.out / "partition_table/partition-table.bin", SITE / (name + "-part.rom")
        )
    print(name, hex(base), slot, capacity, len(exports), "exports")


def sources():
    files = {}
    for folder in (SDK / "lib", ROOT / "lib"):
        for path in sorted(folder.rglob("*.candle")):
            key = path.relative_to(folder).as_posix()
            if (
                key.split("/")[0]
                not in (
                    "embedded",
                    "typed_data",
                    "core",
                    "concurrent",
                    "collection",
                    "panum",
                    "mcp",
                )
                or "tests" in path.parts
                or key.endswith(".web.candle")
            ):
                continue
            files["sdk/lib/" + key] = path.read_text("utf-8-sig")
    files["sdk/pkgs/device_tools/lib/device_tools.candle"] = (
        ROOT / "examples/device_tools/lib/device_tools.candle"
    ).read_text("utf-8-sig")
    examples = {}
    for key in ("console", "async", "flow", "strip", "device_tools", "blink"):
        f = ROOT / "examples" / key / "main.candle"
        if not f.exists():
            f = ROOT / "examples" / (key + ".candle")
        examples[key] = dict(
            source=f.read_text("utf-8-sig"),
            manifest=f.with_name("SKILL.md").read_text("utf-8-sig")
            if f.with_name("SKILL.md").exists()
            else "",
        )
    (SITE / "sdk.json").write_text(
        json.dumps(files, ensure_ascii=False), encoding="utf-8"
    )
    (SITE / "examples.json").write_text(
        json.dumps(examples, ensure_ascii=False), encoding="utf-8"
    )


if __name__ == "__main__":
    sources()
    for name in sys.argv[1:]:
        board(name)
