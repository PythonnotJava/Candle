"""Candle Micro build and device driver. Platform logic lives in loadable adapters."""

from pathlib import Path
from contextlib import contextmanager
import argparse, hashlib, json, os, re, shutil, subprocess as sp, sys, time, tomllib
import yaml

ROOT = Path(__file__).resolve().parent
SDK = ROOT.parent.parent
LOCAL = ROOT / ".local"
BUILD = ROOT / "build"
PY = sys.executable
BIN = os.environ.get("CANDLEM_BIN", str(ROOT / "bin/candlem.exe"))
def sdk_version():
    workspace = SDK / "Cargo.toml"
    if workspace.is_file():
        return tomllib.loads(workspace.read_text("utf-8"))["workspace"]["package"]["version"]
    # Published SDKs include the launcher and libraries, without the Rust workspace.
    launcher = SDK / "bin" / ("candle.exe" if os.name == "nt" else "candle")
    return sp.check_output([launcher, "--version"], text=True).strip().split()[-1]


SDK_VERSION = sdk_version()


def log(s):
    print(s, flush=True)


def run(argv, env=None, cwd=None, quiet=False):
    cmd = list(map(str, argv))
    if not quiet:
        return sp.run(cmd, env=env, cwd=cwd, check=True).returncode
    job = sp.run(cmd, env=env, cwd=cwd, stdout=sp.PIPE, stderr=sp.STDOUT)
    s = job.stdout.decode("utf-8", "replace")
    if job.returncode:
        lines = [line for line in s.splitlines() if len(line) < 900]
        raise RuntimeError("\n".join(lines[-30:]) or s[-1800:])
    return s


def metadata(folder):
    path = folder / "SKILL.md"
    if not path.is_file():
        return {}
    s = path.read_text("utf-8-sig")
    parts = re.split("^---[ \t]*$", s, 2, flags=re.M)
    if len(parts) < 3:
        raise ValueError(f"{path}: missing frontmatter")
    return yaml.safe_load(parts[1])["metadata"]


def manifest(folder):
    return metadata(folder).get("embedded", {}) or {}


def resolve_entry(path):
    p = Path(path).resolve()
    if p.name == "SKILL.md":
        p = p.parent
    if p.is_dir():
        spec = metadata(p)
        file = (p / spec.get("mcp", {}).get("entry", "main.candle")).resolve()
        if not file.is_relative_to(p):
            raise ValueError("entry outside project")
        return file
    return p


def device_path(board, port):
    name = hashlib.sha256((board + "#" + str(port).upper()).encode()).hexdigest()[:20]
    return LOCAL / "devices" / (name + ".json")


def save_catalog(ctx, port):
    dest = device_path(ctx.cfg["id"], port)
    dest.parent.mkdir(exist_ok=True, parents=True)
    tmp = dest.with_suffix(".tmp")
    tmp.write_text(
        json.dumps(json.loads((ctx.out / "app.json").read_text()).get("mcp")),
        encoding="utf-8",
    )
    tmp.replace(dest)


@contextmanager
def build_lock():
    # The staged sysroot is shared. OS locks are released even on termination.
    BUILD.mkdir(exist_ok=True, parents=True)
    with (BUILD / "compile.lock").open("a+b") as file:
        file.seek(0)
        try:
            if os.name == "nt":
                import msvcrt

                msvcrt.locking(file.fileno(), msvcrt.LK_NBLCK, 1)
            else:
                import fcntl

                fcntl.flock(file, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except OSError as exc:
            raise ValueError("another Micro build or flash is active") from exc
        yield


def project(file):
    for d in file.resolve().parents:
        if d == SDK or (d / ".git").is_dir():
            break
        if (d / "SKILL.md").is_file():
            return d
    return file.resolve().parent


def supports(folder, cfg):
    md = manifest(folder)
    if not isinstance(md, dict):
        raise ValueError(f"{folder}: embedded must be a map")
    for key, actual in [
        ("architectures", cfg["arch"]),
        ("os", cfg["os"]),
        ("board", cfg["id"]),
        ("boards", cfg["id"]),
        ("framework", cfg["platform"]),
    ]:
        need = md.get(key)
        if need and actual not in ([need] if isinstance(need, str) else need):
            raise ValueError(f"{folder}: {key} requires {need}, selected {actual}")
    for key in ["peripherals", "features"]:
        required = md.get(key, [])
        if not isinstance(required, list):
            raise ValueError(f"{folder}: {key} must be an array")
        missing = set(required) - set(cfg["peripherals"])
        if missing:
            raise ValueError(f"{folder}: unavailable {key}: {sorted(missing)}")
    return md


def profile(name):
    if not name or not re.fullmatch("[a-zA-Z0-9_-]+", name):
        raise ValueError("select --board or metadata.embedded.board")
    p = ROOT / "boards" / (name + ".json")
    if not p.is_file():
        raise ValueError(f"unknown board {name}, use candlem boards")
    cfg = json.loads(p.read_text("utf-8-sig"))
    cfg["id"] = name
    return cfg


def sysroot():
    # Stage a private read-only-in-use SDK view. No junctions into the original SDK.
    dest = BUILD / "sysroot"
    wanted = {}
    for lib in [SDK / "lib", ROOT / "lib"]:
        for src in lib.rglob("*.candle"):
            if "tests" not in src.relative_to(lib).parts:
                wanted[dest / "lib" / src.relative_to(lib)] = src
    for p in (dest / "lib").rglob("*.candle"):
        if p not in wanted:
            p.unlink()
    for out, src in wanted.items():
        if (
            not out.is_file()
            or out.stat().st_mtime_ns != src.stat().st_mtime_ns
            or src.stat().st_size != out.stat().st_size
        ):
            out.parent.mkdir(exist_ok=True, parents=True)
            shutil.copy2(src, out)
    return dest


class Context:
    def __init__(self, board, source=None):
        self.source = Path(source).resolve() if source else None
        if not board and source:
            board = manifest(project(self.source)).get("board")
        self.cfg = profile(board)
        self.out = BUILD / board
        self.out.mkdir(parents=True, exist_ok=True)
        self.env = os.environ.copy()
        self.env["CANDLE_LIB"] = os.pathsep.join(
            [str(ROOT / "pkgs"), os.getenv("CANDLE_LIB") or str(SDK / "pkgs")]
        )
        if source:
            md = supports(project(self.source), self.cfg)
            rt = md.get("runtime", {})
            for param in ("stack", "pool", "roots"):
                if param in rt:
                    if not isinstance(rt[param], int) or not 1 <= rt[param] <= 16777216:
                        raise ValueError(f"invalid {param}")
                    self.cfg[param] = rt[param]
            if md.get("profile", "micro") not in ("bare", "micro"):
                raise ValueError("unknown embedded profile")
            self.bare = md.get("profile") == "bare" or rt.get("gc") is False
            self.no_async = rt.get("async") is False
        import importlib

        self.adapter = importlib.import_module(
            "adapters." + self.cfg["platform"].replace("-", "_")
        )

    def call(self, action, *args):
        fn = getattr(self.adapter, action, None)
        if not fn:
            raise ValueError(self.cfg["id"] + " has no " + action + " adapter")
        return fn(self, *args)

    def build(self, check=False, mcp=False):
        cfg = self.cfg
        if check:
            self.out = self.out / "check"
            self.out.mkdir(exist_ok=True)
        if cfg.get("pool", 0) < 128 and not self.bare:
            raise ValueError("pool must be at least 128 bytes")
        if not self.source.is_file() or self.source.suffix != ".candle":
            raise ValueError("expected an existing .candle file")
        ir = self.out / "app.ll"
        log(f"Candle Micro 0.1.0 | {cfg['id']} | {cfg['arch']} | {cfg['os']}")
        spec = metadata(project(self.source))
        if (
            "mcp" in spec
            and (project(self.source) / spec["mcp"]["entry"]).resolve() == self.source
        ):
            mcp = True
        run(
            [
                BIN,
                "__emit",
                self.source,
                sysroot(),
                cfg["triple"],
                ir,
                SDK_VERSION,
                "mcp" if mcp else "app",
            ],
            env=self.env,
        )
        catalog = json.loads(ir.with_suffix(".tools.json").read_text("utf-8"))
        if catalog:
            if self.bare:
                raise ValueError("MCP requires the managed micro profile")
            if "uart" not in cfg["peripherals"]:
                raise ValueError("MCP requires UART")
            catalog.update(
                name=spec.get("package", self.source.stem),
                transport=spec.get("mcp", {}).get("transport", "stdio"),
            )
            log("MCP tools: " + ", ".join(catalog["tools"]))
        for pkg in json.loads(ir.with_suffix(".packages.json").read_text()):
            supports(Path(pkg), cfg)
        from lower import literals

        literals(ir)
        obj = self.out / "candle_app.o"
        flags = (
            ["-Wno-override-module"]
            if cfg["triple"] == "host"
            else ["--target=" + cfg["triple"], *cfg["flags"]]
        )
        run(
            [
                "clang",
                *flags,
                "-Oz",
                "-ffunction-sections",
                "-fdata-sections",
                "-c",
                ir,
                "-o",
                obj,
            ]
        )
        imports = set(
            re.findall(r"\bU\s+([a-zA-Z_]\w*)", run(["llvm-nm", "-u", obj], quiet=True))
        )
        if self.bare:
            cfg["pool"] = 0
            illegal = [
                s
                for s in imports
                if re.match(
                    r"candle_rt_(async_|future_|string_|list_|object_new|.*_to_string|box_|std_format)|td_(alloc|pack)|candle_rt_(cell_new|closure_new|std_format)",
                    s,
                )
                and s != "candle_rt_exception_to_string"
            ]
            if illegal:
                raise ValueError(
                    "bare profile forbids managed allocations: "
                    + ", ".join(sorted(illegal))
                )
        if self.no_async and any(s.startswith("candle_rt_async_") for s in imports):
            raise ValueError("async disabled")
        for cap, pattern in {
            "gpio": "cm_(pin_|digital_)",
            "pwm": "cm_pwm",
            "adc": "cm_adc",
            "i2c": "cm_i2c",
            "spi": "cm_spi",
            "rmt": "cm_pixel",
            "uart": "cm_uart",
        }.items():
            if cap not in cfg["peripherals"] and any(
                re.match(pattern, s) for s in imports
            ):
                raise ValueError(f"peripheral {cap} unavailable on {cfg['id']}")
        origins = [
            *ROOT.glob("runtime/*.c"),
            *(ROOT / "platforms" / cfg["platform"]).rglob("*.c"),
        ]
        runtime = "\n".join(p.read_text("utf-8") for p in origins)
        known = set(re.findall(r"\b(?:cm_|td_|candle_rt_)\w+(?=\s*\()", runtime))
        # Include names supplied by the math wrapper macro.
        known.update("candle_rt_math_" + s for s in re.findall(r"FN\((\w+),", runtime))
        unknown = sorted(
            s
            for s in imports
            if not s.startswith("__")
            and s not in known
            and s
            not in (
                "_fltused",
                "memcpy",
                "memset",
                "memmove",
                "sqrt",
                "sin",
                "cos",
                "pow",
                "floor",
                "ceil",
                "fabs",
                "exp",
                "log",
            )
        )
        if unknown:
            raise ValueError(
                "M0012: unsupported platform functions: " + ", ".join(unknown)
            )
        if check:
            log("check passed")
            return
        (self.out / "app.json").unlink(missing_ok=True)
        self.call("build")
        (self.out / "app.json").write_text(
            json.dumps(
                dict(
                    source=str(self.source),
                    target=cfg,
                    imports=sorted(imports),
                    mcp=catalog,
                    image=self.image_id(),
                ),
                indent=2,
            )
        )
        log("Built " + str(self.out))

    def image_id(self):
        name = {
            "esp-idf": "candle_micro.bin",
            "cortex-m": "firmware.elf",
            "host": "app.exe",
        }.get(self.cfg["platform"])
        if not name:
            return None
        return hashlib.sha256((self.out / name).read_bytes()).hexdigest()


def port(value):
    if not value:
        raise ValueError("select a serial device with --port")
    return value


def main():
    p = argparse.ArgumentParser(
        prog="candlem", description="Candle Micro · independent embedded compiler"
    )
    p.add_argument(
        "command",
        choices=[
            "boards",
            "ports",
            "build",
            "check",
            "run",
            "flash",
            "simulate",
            "monitor",
            "web",
            "version",
            "mcp",
        ],
    )
    p.add_argument(
        "--mcp",
        action="store_true",
        help="select the MCP dispatch loop even if main is present",
    )
    p.add_argument("--expect-image", help=argparse.SUPPRESS)
    p.add_argument("--transport", choices=["http", "stdio"])
    p.add_argument("source", nargs="?")
    p.add_argument("--board", "-b")
    p.add_argument("--port", "-p")
    p.add_argument("--baud", type=int, default=115200)
    p.add_argument(
        "--release", action="store_true", help="size-optimized build (default)"
    )
    p.add_argument(
        "--full",
        action="store_true",
        help="also replace bootloader and partition table",
    )
    p.add_argument("--http", type=int, default=8073)
    p.add_argument("--bind", default="127.0.0.1")
    p.add_argument("--timeout", type=float, default=12)
    a = p.parse_args()
    if a.source:
        a.source = resolve_entry(a.source)
    if a.command == "mcp":
        transport = a.transport or (
            metadata(project(a.source)).get("mcp", {}).get("transport")
            if a.source
            else None
        )
        if transport == "http":
            if not os.getenv("CANDLEM_MCP_TOKEN"):
                raise ValueError("set CANDLEM_MCP_TOKEN for HTTP MCP")
            import studio

            return studio.start(a)
        import bridge

        return bridge.stdio(a)
    if a.command == "version":
        return log("Candle Micro 0.1.0 / Candle " + SDK_VERSION)
    if a.command == "boards":
        for entry in sorted((ROOT / "boards").glob("*.json")):
            b = profile(entry.stem)
            log(
                f"{entry.stem:18} {b['arch']:10} {b['os']:12} {', '.join(b['peripherals'])}"
            )
        return
    if a.command == "ports":
        import serial.tools.list_ports

        for d in serial.tools.list_ports.comports():
            log(f"{d.device}: {d.description}")
        return
    if a.command == "monitor":
        import serial

        with serial.Serial(port(a.port), a.baud, timeout=0.15) as stream:
            while True:
                sys.stdout.buffer.write(stream.read(stream.in_waiting or 1))
                sys.stdout.flush()
    if a.command == "web":
        import studio

        return studio.start(a)
    if a.command != "flash" and not a.source:
        raise ValueError("pass a Candle file")
    if a.command == "flash" and a.source:
        raise ValueError(
            "flash uses the last built image. Use run FILE to build and flash a source file."
        )
    with build_lock():
        execute(a)


def execute(a):
    ctx = Context(a.board, a.source)
    if a.command != "flash":
        ctx.build(a.command == "check", a.mcp)
    if a.command == "simulate":
        ctx.call("simulate", a.timeout)
    if a.command == "run" and ctx.cfg["platform"] == "host":
        ctx.call("simulate", a.timeout)
    elif a.command in ("flash", "run"):
        if not (ctx.out / "app.json").is_file():
            raise ValueError("build a firmware image first")
        image = ctx.image_id()
        if image != json.loads((ctx.out / "app.json").read_text()).get("image") or (
            a.expect_image and image != a.expect_image
        ):
            raise ValueError("image changed since build. Rebuild and retry.")
        ctx.call("flash", a.port, a.full)
        save_catalog(ctx, a.port)


if __name__ == "__main__":
    try:
        main()
    except KeyboardInterrupt:
        sys.exit(130)
    except (
        ValueError,
        OSError,
        KeyError,
        RuntimeError,
        sp.SubprocessError,
        yaml.YAMLError,
    ) as e:
        print("candlem:", e, file=sys.stderr)
        sys.exit(1)
