"""Measure a local Grandeur demo on an isolated Windows desktop. Needs pywin32."""
import argparse
import csv
import ctypes as ct
import msvcrt
import os
from pathlib import Path
from statistics import median
import tempfile
import time

import win32con
import win32event
import win32gui
import win32process
import win32service

ROOT = Path(__file__).resolve().parents[2]


class Counters(ct.Structure):
    # PROCESS_MEMORY_COUNTERS_EX2 on x64
    _fields_ = [("cb", ct.c_uint32), ("faults", ct.c_uint32)] + [
        (name, ct.c_size_t) for name in (
            "peak", "working_set", "peak_paged", "paged", "peak_nonpaged",
            "nonpaged", "pagefile", "peak_pagefile", "private_bytes",
            "private_working_set", "shared_commit",
        )
    ]


def memory(process):
    c = Counters()
    c.cb = ct.sizeof(c)
    if not ct.windll.kernel32.K32GetProcessMemoryInfo(
        ct.c_void_p(int(process)), ct.byref(c), c.cb
    ):
        raise ct.WinError()
    if not c.private_working_set:
        raise RuntimeError("PROCESS_MEMORY_COUNTERS_EX2 is unavailable")
    return [v / 2**20 for v in (c.private_working_set, c.working_set, c.private_bytes, c.peak)]


def sample(path, desktop, name, force_gpu=False):
    env = dict(os.environ, GRANDEUR_TRACE_FRAME="1")
    for key in ("GRANDEUR_GPU", "GRANDEUR_BACKEND", "GRANDEUR_VALIDATION", "CANDLE_GC_STRESS"):
        env.pop(key, None)
    if force_gpu:
        env["GRANDEUR_BACKEND"] = "dx12"

    with tempfile.TemporaryDirectory() as folder, open(os.devnull, "rb") as null:
        log = Path(folder) / "trace.log"
        with log.open("wb") as output:
            info = win32process.STARTUPINFO()
            info.lpDesktop = name
            info.dwFlags = win32con.STARTF_USESTDHANDLES
            info.hStdOutput = info.hStdError = msvcrt.get_osfhandle(output.fileno())
            info.hStdInput = msvcrt.get_osfhandle(null.fileno())
            for handle in (info.hStdError, info.hStdInput):
                os.set_handle_inheritable(handle, True)
            process, thread, pid, _ = win32process.CreateProcess(
                str(path.resolve()), None, None, None, True, win32con.CREATE_NO_WINDOW,
                env, str(ROOT), info,
            )
            thread.Close()
            try:
                deadline = time.monotonic() + 15
                while b"grandeur: frame 1 " not in log.read_bytes():
                    if time.monotonic() >= deadline or win32event.WaitForSingleObject(process, 50) == 0:
                        raise RuntimeError(f"no frame from {path}: {log.read_bytes()[-600:]!r}")
                # Compare idle processes at the same time after first paint.
                time.sleep(0.6)
                readings = []
                for _ in range(3):
                    if win32event.WaitForSingleObject(process, 200) == 0:
                        raise RuntimeError(f"{path} exited while measuring")
                    readings.append(memory(process))
                return list(map(median, zip(*readings)))
            finally:
                # Only close windows owned by the child we just launched.
                try:
                    for hwnd in desktop.EnumDesktopWindows():
                        if win32process.GetWindowThreadProcessId(hwnd)[1] == pid:
                            win32gui.PostMessage(hwnd, win32con.WM_CLOSE, 0, 0)
                finally:
                    if win32event.WaitForSingleObject(process, 1000) != 0:
                        win32process.TerminateProcess(process, 0)
                        win32event.WaitForSingleObject(process, 1000)
                    process.Close()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path)
    parser.add_argument("--before", type=Path)
    parser.add_argument("--rounds", type=int, default=5)
    parser.add_argument("--out", type=Path, default=ROOT / "build/native-bench/working-set.csv")
    args = parser.parse_args()
    if args.rounds < 1:
        parser.error("--rounds must be positive")
    variants = [("default", args.exe), ("dx12", args.exe)]
    if args.before:
        variants.insert(0, ("before", args.before))
    results = {key: [] for key, _ in variants}
    args.out.parent.mkdir(parents=True, exist_ok=True)
    name = f"CandleMemory{os.getpid()}"
    desktop = win32service.CreateDesktop(name, 0, 0x01ff, None)
    try:
        with args.out.open("w", newline="", encoding="utf-8") as output:
            writer = csv.writer(output)
            writer.writerow(["round", "mode", "private_ws_mib", "ws_mib", "commit_mib", "peak_ws_mib"])
            for i in range(args.rounds):
                for key, exe in variants:
                    values = sample(exe, desktop, name, key == "dx12")
                    results[key].append(values)
                    writer.writerow([i + 1, key, *values])
                    output.flush()
                variants.reverse()
    finally:
        desktop.CloseDesktop()
    for key, values in results.items():
        print(key, *(f"{median(column):.3f}" for column in zip(*values)))


if __name__ == "__main__":
    main()
