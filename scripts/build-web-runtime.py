"""Maintainer tooling. Regenerate prelinked runtime images, never run by candlec."""
from pathlib import Path
import os
import argparse
import subprocess
import shutil
import re
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]
SRC = ROOT / "runtime/web"
OUT = SRC / "images"


def build(kind, emcc):
    web, mt = kind != "wasi", kind == "mt"
    args = ["-O2", "-g2", "-Wno-experimental", "-Wno-pthreads-mem-growth"]
    if web:
        args += ["-DCANDLE_WEB=1"]
    if mt:
        args += ["-pthread", "-DCANDLE_WEB_THREADS=32"]
    sources = [p for p in sorted(SRC.glob("*.c")) if web or not p.name.startswith("browser") or p.name=="browser_json.c"]
    exe = ".exe" if os.name == "nt" else ""
    nm = emcc.parent.parent / "bin" / ("llvm-nm" + exe)
    cmd = [sys.executable, str(emcc.with_suffix(".py"))] if emcc.suffix in (".bat", ".py") else [str(emcc)]
    with tempfile.TemporaryDirectory(prefix="candle-runtime-") as d:
        subprocess.run(cmd + args + ["-c", *sources], cwd=d, check=True)
        objects = sorted(Path(d).glob("*.o"))
        symbols = subprocess.check_output([str(nm) if nm.exists() else "llvm-nm", "--defined-only", "--extern-only", *objects], text=True)
        exports = sorted({line.split()[-1] for line in symbols.splitlines()
                          if len(line.split()) == 3 and line.split()[-1].startswith(("cw_", "candle_", "cweb_", "td_"))})
        name = {"single":"main.js","mt":"main.mt.js","wasi":"standalone.wasm"}[kind]
        opts = ["--no-entry", "-sALLOW_MEMORY_GROWTH=1", "-sWASM_BIGINT=1",
                "-sSTACK_SIZE=2097152", "-sALLOW_TABLE_GROWTH=1",
                # Reserve the stack, globals and room for a normal GC cycle.
                # The page sizes shared memory for its configured thread count.
                "-sINITIAL_MEMORY=" + str((12 if web else 32)*1024*1024),
                "-Wl,--export=__stack_pointer", "-Wl,--export-table"]
        # One option per line keeps Windows command lines below their limit.
        rsp = Path(d)/"api.rsp"
        rsp.write_text("\n".join("-Wl,--export=" + s for s in exports), encoding="ascii")
        if web:
            bridge = Path(d)/"bridge.js"
            bridge.write_text("Module['cwInstance'] = function() { return wasmExports; }; "
                              "Module['cwHeap'] = function() { return HEAPU8; }; "
                              "Module['cwMemory'] = function() { return wasmMemory; };\n")
            opts += ["-sEXIT_RUNTIME=0", "-sENVIRONMENT=web,worker", "-sFILESYSTEM=0", "--pre-js", bridge]
            if mt:
                opts += ["-sPTHREAD_POOL_SIZE=Module['candleThreads']-1", "-sPTHREAD_POOL_SIZE_STRICT=2",
                         "-sDEFAULT_PTHREAD_STACK_SIZE=1048576"]
        else:
            opts += ["-sSTANDALONE_WASM=1", "-sPURE_WASI=1"]
        subprocess.run(cmd + args + [*objects, *opts, "@"+str(rsp), "-o", name], cwd=d, check=True)
        OUT.mkdir(exist_ok=True)
        for f in sorted(Path(d).glob("main.*" if web else name)):
            if f.suffix not in (".wasm",".js"): continue
            if f.name.endswith(".worker.js"): continue  # emcc 3.1.64 writes an unused placeholder
            if f.suffix == ".js":
                # Retain entry points actually used by JS and omit internal C
                # aliases that become unreachable after per-application linking.
                text = f.read_text("utf-8")
                notice = (SRC / "NOTICE.txt").read_text("utf-8").split("Copyright (c) 2010-2014 Emscripten authors", 2)[1].split("=====")[0]
                output = ["/*! Copyright (c) 2010-2014 Emscripten authors" + notice.strip("\n") + " */"]
                for line in text.splitlines():
                    match = re.match(r"var (_(?:td_|candle_|cweb_|cw_)\w+) = ", line)
                    if match and not match[1].startswith("_candle_web_") and not re.search(
                        r"\b" + match[1] + r"\b", text.replace(line, "")):
                        continue
                    if line.strip().startswith("//") or not line.strip():
                        continue
                    output.append(line)
                script = "\n".join(output)+"\n"
                # Release packaging removes web_* JS functions absent from the
                # final Wasm import section. Refuse an unfamiliar glue layout.
                names = set(re.findall(r"^function (web_\w+)\(", script, re.M))
                if not names:
                    raise RuntimeError("No browser bindings found")
                for symbol in names:
                    if (len(re.findall(r"\b" + symbol + r"\b", script)) != 3 or
                        f"/** @export */ {symbol}: {symbol}" not in script or
                        not re.search(r"^function " + symbol + r"\(.*?^}\s*$", script, re.M | re.S)):
                        raise RuntimeError(f"Unexpected JS binding layout for {symbol}")
                (OUT / f.name).write_bytes(script.encode("utf-8"))
            else:
                shutil.copyfile(f, OUT/f.name)
            print(f.name, f.stat().st_size, len(exports), "symbols")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--emcc", default=os.getenv("CANDLE_EMCC") or shutil.which("emcc"), type=Path)
    parser.add_argument("kinds", nargs="*", default=["wasi", "single", "mt"])
    args = parser.parse_args()
    if not args.emcc:
        parser.error("Prebuilding the runtime requires emcc")
    for target in args.kinds:
        build(target, args.emcc.resolve())
