"""Exercise the installed SDK with a standalone project and stale package copies."""
import argparse
import os
from pathlib import Path
import subprocess
import tempfile

SDK = Path(__file__).resolve().parents[1]
EXE = ".exe" if os.name == "nt" else ""
CC = SDK / "bin" / ("candlec" + EXE)
ADD = bytes.fromhex(
    "0061736d01000000 01070160027f7f017f 03020100 070701036164640000"
    " 0a09010700200020016a0b"
)


def run(root, *argv, stress=False):
    """Run outside the checkout to avoid implicit SDK or package discovery."""
    env = dict(os.environ, CANDLE_ROOT=str(SDK), CANDLE_LIB=str(root / "stale"))
    if stress:
        env["CANDLE_GC_STRESS"] = "1"
    proc = subprocess.run(argv, cwd=root, env=env, capture_output=True, timeout=90)
    if proc.returncode:
        log = (proc.stdout + proc.stderr).decode("utf8", "replace")
        raise RuntimeError(f"{argv} exited with {proc.returncode}\n{log}")
    return proc.stdout.decode("utf8").strip().splitlines()


def main():
    """Check byte views, callbacks, pools, limits, console capture and GC lifetime."""
    options = argparse.ArgumentParser(description=__doc__)
    options.add_argument("--clang", action="store_true", help="compile an independent wasm32 C guest with clang and wasm-ld")
    config = options.parse_args()
    with tempfile.TemporaryDirectory(prefix="candle wasm ") as temp:
        root = Path(temp)
        for name in ("typed_data", "wasm"):
            directory = root / "stale" / name / "lib"
            directory.mkdir(parents=True)
            for mod in (name, "native"):
                (directory / (mod + ".candle")).write_text("invalid stale package!", encoding="utf8")
        binary = root / "加法.wasm"
        binary.write_bytes(ADD)
        cases = [
            ("typed_data/examples/packed", ["1920", "0.4", "64"], []),
            ("wasm/examples/add", ["30", "42"], []),
            ("wasm/examples/memory", ["100"], []),
            ("wasm/examples/parallel", ["338350"], []),
            ("wasm/tests/conformance", ["wasm-ok"], [binary]),
        ]
        if config.clang:
            guest = root / "pixels.wasm"
            run(root, "clang", "--target=wasm32", "-O3", "-nostdlib", "-Wl,--no-entry",
                "-Wl,--export=pixel_buffer", "-Wl,--export=invert", "-Wl,--export-memory",
                SDK / "lib" / "wasm" / "examples" / "pixels.c", "-o", guest)
            cases.append(("wasm/examples/pixels", ["573", "191"], [guest]))
        for case, expected, args in cases:
            source = SDK / "lib" / (case + ".candle")
            local = root / source.name
            local.write_bytes(source.read_bytes())
            exe = root / (source.stem + EXE)
            interpreted = run(root, CC, "run", local, "--backend", "interpreter", "--", *args)
            run(root, CC, "build", local, "--release", "-o", exe)
            native = run(root, exe, *args)
            if interpreted != expected or native != expected:
                raise RuntimeError((case, interpreted, native, expected))
            if args and run(root, exe, *args, stress=True) != expected:
                raise RuntimeError("GC stress failed")
            print(f"{case} passed ({exe.stat().st_size} bytes)")
        print("Both backends passed, including conflicting packages and native GC stress.")


if __name__ == "__main__":
    main()
