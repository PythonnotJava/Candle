from driver import *


def build(c):
    flags = ["-DCM_POOL=" + str(c.cfg["pool"]), "-DCM_ROOTS=" + str(c.cfg["roots"])]
    run(
        [
            "clang",
            "-Os",
            "-I",
            ROOT / "runtime",
            *flags,
            *list((ROOT / "runtime").glob("*.c")),
            ROOT / "platforms/host/hal.c",
            c.out / "candle_app.o",
            "-o",
            c.out / "app.exe",
            *(["-lm"] if os.name != "nt" else []),
        ],
        quiet=True,
    )


def simulate(c, timeout):
    sp.run([str(c.out / "app.exe")], timeout=timeout, check=True)
