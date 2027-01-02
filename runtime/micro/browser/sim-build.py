"""Build the board runtime for use by the browser instruction simulator."""

import os, shutil, subprocess, sys
from pathlib import Path

here = Path(__file__).resolve().parent
root = here.parent
sysroot = Path(
    os.getenv("WASM_SYSROOT")
    or Path(shutil.which("emcc") or "emcc").parent / "cache/sysroot"
)
tmp = root / "build/pages/sim"
tmp.mkdir(exist_ok=True, parents=True)
link = (here / "hal/link.c").read_text()
(tmp / "alu.c").write_text('#include "micro.h"\n' + link[link.index("typedef union") :])
# Keep native callback addresses intact. The simulator calls back into its CPU.
for f in (root / "runtime").glob("*.c"):
    src = f.read_text().replace(
        "f->resume(f);", "host_callback((W)f->resume,(W)f,0,0);"
    )
    src = src.replace("tasks[i](env[i]);", "host_callback((W)tasks[i],(W)env[i],0,0);")
    src = src.replace(
        "v = fold(v, fn(env, a), op);",
        "v = fold(v, host_callback((W)fn,(W)env,a,2), op);",
    )
    src = src.replace(
        "v = fold(v, fn(a), op);", "v = fold(v, host_callback((W)fn,0,a,1), op);"
    )
    src = src.replace("    fn(a);", "    host_callback((W)fn,0,a,1);")
    src = src.replace(
        "double x = fn(env, a);",
        "I word = host_callback((W)fn,(W)env,a,2); double x; memcpy(&x,&word,8);",
    )
    (tmp / f.name).write_text(
        src.replace(
            '#include "micro.h"', '#include "micro.h"\nextern I host_callback(W,W,I,W);'
        )
    )
for size in [24576, 6144, 2048]:
    subprocess.run(
        [
            "clang",
            "--target=wasm32-unknown-unknown",
            "-isystem",
            str(sysroot / "include"),
            "-nostdlib",
            "-ffreestanding",
            "-fno-builtin",
            "-Oz",
            "-Wl,--export-all",
            "-Wl,--no-entry",
            "-Wl,--allow-undefined",
            "-Wl,--initial-memory=1048576",
            "-I",
            root / "runtime",
            "-DCM_POOL=" + str(size),
            "-DCM_ROOTS=" + ("256" if size > 8192 else "96"),
            *tmp.glob("*.c"),
            here / "hal/simulator.c",
            "-o",
            here / "site" / ("sim-" + str(size) + ".wasm"),
        ],
        check=True,
    )
