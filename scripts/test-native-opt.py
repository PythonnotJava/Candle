"""Check Release reachability, native linkage and the opt-in Windows 2D renderer.

Run with an installed SDK. --baseline accepts the path to a second installed
candlec for before/after comparisons. No changes are made to either SDK.
"""
import argparse
import hashlib
import os
from pathlib import Path
from statistics import median
import struct
import subprocess
import tempfile
from time import perf_counter

ROOT = Path(__file__).resolve().parents[1]
WINDOWS = os.name == "nt"
EXT = ".exe" if WINDOWS else ""
HELLO = 'int main() { print("hello"); return 0; }\n'
MARK = "DCE_ONLY_9D241"
GUI = "import grandeur.abstraction.ffi;\n"
CASES = {
    "base": HELLO,
    "unused": f'void unusedProbe() {{ print("{MARK}"); }}\n' + HELLO,
    "zimport": "import zlib;\n" + HELLO,
    "zused": 'import zlib;\nint main() { print(Zlib.compressString("hello").length); return 0; }\n',
}
GUI_CASES = {
    "guiimport": GUI + HELLO,
    "window": GUI + 'void frame() { grandeur_quit(); }\n'
                    'int main() { grandeur_open_window("Test",360.0,260.0); grandeur_run(frame); return 0; }\n',
    "raster": GUI + '''
int main() {
    if (grandeur_png_begin(160,120,96)==0) { return 1; }
    grandeur_background(4278585886);
    grandeur_fill(2.0,3.0,80.0,40.0,2.0,4294954000);
    return grandeur_png_end("test.png")==0 ? 1 : 0;
}
''',
}


def subsystem(exe):
    data = exe.read_bytes()
    offset = struct.unpack_from("<I", data, 60)[0]
    return struct.unpack_from("<H", data, offset + 24 + 68)[0]


def suite(directory, compiler, *, baseline, repeats, gui, demo, gallery):
    directory.mkdir()
    env = dict(os.environ)
    env.pop("CANDLE_ROOT", None)
    env.pop("CANDLE_NO_CACHE", None)
    env["CANDLE_TRACE_CACHE"] = "1"
    env["CANDLE_LIB"] = str(ROOT / "pkgs")

    def run(command, expect=0):
        p = subprocess.run(command, cwd=directory, env=env, capture_output=True, timeout=120)
        if p.returncode != expect:
            raise AssertionError((command, p.returncode, p.stderr.decode(errors="replace")[-2000:]))
        return p

    cases = CASES.copy()
    if gui:
        cases.update(GUI_CASES)
    if demo:
        cases["mandelbrot"] = (ROOT / "pkgs/grandeur/examples/mandelbrot/mandelbrot.candle")
    if gallery:
        cases["grandeur_gallery"] = ROOT / "pkgs/grandeur/examples/grandeur/grandeur_gallery.candle"
    results = {}
    for name, source in cases.items():
        if isinstance(source, Path):
            src = source
        else:
            src = directory / (name + ".candle")
            src.write_text(source, encoding="utf8")
        for cpu in ([False, True] if not baseline and name in ("window", "raster", "mandelbrot") else [False]):
            tag = name + ("-cpu" if cpu else "")
            exe = directory / (tag + EXT)
            cmd = [compiler, "build", src, "--release", "-o", exe]
            artifacts = directory / "build/release" / name
            if cpu:
                artifacts /= "grandeur-cpu"
                cmd += ["--grandeur", "cpu"]
            times = []
            for attempt in range(repeats + 1):
                start = perf_counter()
                p = run(cmd)
                times.append((perf_counter() - start) * 1000)
                if attempt and not baseline:
                    assert b"native cache: hit" in p.stderr, (tag, p.stderr)
            ir = (artifacts / (name + ".ll")).read_bytes()
            size = exe.stat().st_size
            results[tag] = size
            print(f"{directory.name:8} {tag:16} {len(ir):9} {size:10} {times[0]:8.1f} {median(times[1:]):8.1f}", flush=True)
            if name in ("raster", "mandelbrot"):
                image = directory / "test.png"
                if image.exists():
                    image.unlink()
                run([exe] if name == "raster" else [exe, "--png", image, "720", "480"])
                data = image.read_bytes()
                assert data.startswith(b"\x89PNG\r\n\x1a\n")
                results[tag + "_hash"] = hashlib.sha256(data).hexdigest()
            elif name in ("window", "grandeur_gallery"):
                assert subsystem(exe) == 2
            elif name == "zused":
                assert int(run([exe]).stdout) > 0
            else:
                if WINDOWS and not baseline:
                    assert subsystem(exe) == 3, tag
                assert run([exe]).stdout.strip() == b"hello"
            if name == "unused" and not baseline:
                assert MARK.encode() not in ir and b"@unusedProbe(" not in ir
    if not baseline:
        assert results["unused"] == results["base"]
        assert results["zimport"] < results["zused"]
        if gui:
            assert results["guiimport"] == results["base"]
            assert results["window-cpu"] < results["window"]
            assert results["raster_hash"] == results["raster-cpu_hash"]
            unsupported = directory / "mesh.candle"
            unsupported.write_text(GUI + "int main() { print(grandeur_mesh_create()); return 0; }", encoding="utf8")
            for mode in ["--debug", "--release"]:
                p = run([compiler, "build", unsupported, mode, "--grandeur", "cpu"], expect=1)
                assert b"grandeur_mesh_create" in p.stderr and b"--grandeur auto" in p.stderr
        if demo:
            assert results["mandelbrot_hash"] == results["mandelbrot-cpu_hash"]
        invalid = directory / "invalid.candle"
        invalid.write_text("void unused() { noSuchFunction(); }\n" + HELLO, encoding="utf8")
        assert b"noSuchFunction" in run([compiler, "build", invalid, "--release"], expect=1).stderr
    return results


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--compiler", type=Path, default=ROOT / "bin" / ("candlec" + EXT))
    parser.add_argument("--baseline", type=Path)
    parser.add_argument("--repeats", type=int, default=3)
    parser.add_argument("--gui", action="store_true", help="also test both Windows GUI renderers")
    parser.add_argument("--demo", action="store_true", help="include the local Windows Mandelbrot example")
    parser.add_argument("--gallery", action="store_true", help="measure the full local Grandeur gallery without opening a window")
    args = parser.parse_args()
    if args.repeats < 1 or ((args.gui or args.demo or args.gallery) and not WINDOWS):
        parser.error("use at least one repeat and run GUI cases on Windows")
    with tempfile.TemporaryDirectory(prefix="candle-native-") as folder:
        print("SDK      sample            IR bytes  EXE bytes  cold ms  warm ms")
        config = dict(repeats=args.repeats, gui=args.gui or args.demo, demo=args.demo, gallery=args.gallery)
        if args.baseline:
            old = suite(Path(folder)/"before", args.baseline.resolve(), baseline=True, **config)
        new = suite(Path(folder)/"after", args.compiler.resolve(), baseline=False, **config)
        if args.baseline:
            for k, value in old.items():
                if k.endswith("_hash"):
                    assert value == new[k], k
    print("Native optimization checks passed.")


if __name__ == "__main__":
    main()
