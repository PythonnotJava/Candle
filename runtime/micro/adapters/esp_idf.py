"""ESP-IDF integration for supported RISC-V profiles, isolated per target."""

from driver import *


def environment(c):
    env = c.env.copy()
    env.update(
        IDF_PATH=str(Path(env.get("CANDLEM_IDF", LOCAL / "esp-idf-v5.4.2"))),
        IDF_TOOLS_PATH=str(LOCAL),
        IDF_COMPONENT_MANAGER="0",
        IDF_PYTHON_ENV_PATH=str(Path(PY).parent.parent),
        ESP_ROM_ELF_DIR=str(LOCAL / "rom"),
    )
    env["PATH"] = os.pathsep.join(
        [str(LOCAL / "riscv32-esp-elf/bin"), str(Path(PY).parent), env["PATH"]]
    )
    return env


def build(c):
    env = environment(c)
    platform = ROOT / "platforms/esp-idf"
    cfg = c.cfg
    options = [
        f"-DCM_POOL_BYTES={cfg['pool']}",
        f"-DCM_ROOT_COUNT={cfg['roots']}",
        "-DIDF_TARGET=" + cfg["target"],
        "-DPYTHON=" + PY,
        "-DPYTHON_DEPS_CHECKED=1",
        "-DSDKCONFIG=" + (c.out / "sdkconfig").as_posix(),
        "-DSDKCONFIG_DEFAULTS=" + (c.out / "defaults").as_posix(),
    ]
    defaults = (
        (platform / "defaults")
        .read_text()
        .replace("STACK_SIZE=8192", "STACK_SIZE=" + str(cfg["stack"]))
        .replace("FLASHSIZE_4MB", "FLASHSIZE_" + str(cfg["flash"] // 1048576) + "MB")
    )
    key = json.dumps(
        [
            options,
            defaults,
            env["IDF_PATH"],
            sorted(p.name for p in (ROOT / "runtime").glob("*.c")),
        ]
    )
    stamp = c.out / "config-key"
    if (
        not stamp.exists()
        or stamp.read_text() != key
        or not (c.out / "build.ninja").exists()
    ):
        log("Configuring ESP-IDF ...")
        (c.out / "defaults").write_text(defaults)
        (c.out / "sdkconfig").unlink(missing_ok=True)
        run(
            ["cmake", "-S", platform, "-B", c.out, "-G", "Ninja", *options],
            env=env,
            quiet=True,
        )
        stamp.write_text(key)
    run(["cmake", "--build", c.out, "-j", "10"], env=env, quiet=True)
    log(
        "Application image: "
        + str((c.out / "candle_micro.bin").stat().st_size)
        + " bytes"
    )


def metadata(c):
    info = json.loads((c.out / "flasher_args.json").read_text())
    if info["extra_esptool_args"]["chip"] != c.cfg["target"]:
        raise ValueError("image target mismatch")
    return info


def flash(c, device, full):
    meta = metadata(c)
    args = [
        PY,
        "-m",
        "esptool",
        "--chip",
        c.cfg["target"],
        "--port",
        port(device),
        "--baud",
        "460800",
    ]
    if full:
        run(
            [
                *args,
                "write_flash",
                *meta["write_flash_args"],
                *[v for item in meta["flash_files"].items() for v in item],
            ],
            cwd=c.out,
        )
    else:
        app = meta["app"]
        # Read back the installed partition table. Default writes only fit a
        # factory app, never OTA-selected slots or adjacent data partitions.
        import struct, tempfile

        with tempfile.TemporaryDirectory(dir=c.out) as d:
            table = Path(d) / "part.bin"
            run(
                [*args, "read_flash", meta["partition-table"]["offset"], "4096", table],
                cwd=c.out,
                quiet=True,
            )
            entries = struct.iter_unpack("<HBBII16sI", table.read_bytes()[:0xC00])
            slots = [
                n
                for magic, t, sub, off, n, _, _ in entries
                if magic == 0x50AA
                and t == 0
                and sub == 0
                and off == int(app["offset"], 0)
            ]
            if not slots or (c.out / app["file"]).stat().st_size > slots[0]:
                raise ValueError(
                    "no matching factory partition. Check layout and back up before using --full"
                )
        run([*args, "write_flash", app["offset"], app["file"]], cwd=c.out)


def simulate(c, timeout):
    meta = metadata(c)
    from bridge import probe

    image = json.loads((c.out / "app.json").read_text())
    symbols = image["imports"]
    packet, expected = probe(image.get("mcp"))
    for capability in c.cfg.get("simulation_excludes", []):
        if any(s.startswith("cm_" + capability) for s in symbols):
            raise ValueError(
                f"QEMU cannot model {capability} initialization for this profile. Use hardware."
            )
    name = c.cfg["emulator"]
    emu = shutil.which(name) or LOCAL / "emulator/qemu/bin" / (name + ".exe")
    data = bytearray(b"\xff" * c.cfg["flash"])
    for address, item in meta["flash_files"].items():
        offset = int(address, 0)
        v = (c.out / item).read_bytes()
        data[offset : offset + len(v)] = v
    (c.out / "sim.bin").write_bytes(data)
    p = sp.Popen(
        [
            emu,
            "-machine",
            c.cfg["target"],
            "-nographic",
            "-drive",
            "file=sim.bin,if=mtd,format=raw",
            "-no-reboot",
        ],
        cwd=c.out,
        stdout=sp.PIPE,
        stderr=sp.STDOUT,
        stdin=sp.PIPE,
    )
    import threading

    timer = threading.Timer(timeout, p.kill)
    timer.start()
    try:
        for raw in p.stdout:
            s = raw.decode("utf-8", "replace").strip()
            if s:
                log(s)
            if packet and s == "Candle Micro ready":
                time.sleep(0.15)
                p.stdin.write(packet)
                p.stdin.flush()
            if expected and raw.strip() == expected:
                log("MCP dispatch ready")
                return
            if s == "Candle Micro exit 0":
                return
            if s.startswith(("Candle panic:", "Candle Micro exit ")):
                break
        raise RuntimeError("simulation failed or timed out")
    finally:
        timer.cancel()
        if p.poll() is None:
            p.kill()
        p.wait()
