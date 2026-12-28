"""Release builds, interleaved process timings and verified 64-bit checksums."""

import argparse
import csv
import json
import os
from pathlib import Path
import random
import statistics
import subprocess
import time

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
OUT = ROOT / "build" / "native-bench"
EXT = ".exe" if os.name == "nt" else ""
EXPECTED = {"recurrence": 750001063395, "prime": 78497, "orbit": 38484916}


def build_candle(root, name, source="bench.candle"):
    exe = OUT / (name + EXT)
    env = dict(os.environ, CANDLE_ROOT=str(root), CANDLE_LIB=str(root / "pkgs"))
    subprocess.run(["cargo", "build", "--locked", "--release", "-p", "candle-cli"],
                   cwd=root, env=env, check=True)
    compiler = root / "target" / "release" / ("candlec" + EXT)
    # Use each compiler's own prelude, even when comparing two checkouts.
    src = root / "build" / "native-bench" / source
    src.parent.mkdir(parents=True, exist_ok=True)
    src.write_bytes((HERE / source).read_bytes())
    subprocess.run([compiler, "build", src, "--release", "-o", exe],
                   cwd=src.parent, env=env, check=True)
    return exe


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--baseline", type=Path, help="separate Candle source checkout")
    parser.add_argument("--workers", type=int, default=min(8, os.cpu_count() or 1))
    parser.add_argument("--rounds", type=int, default=7)
    args = parser.parse_args()
    if not 1 <= args.workers <= (os.cpu_count() or 1) or args.rounds < 1:
        parser.error("invalid worker or round count")
    OUT.mkdir(parents=True, exist_ok=True)
    executables = {}
    if args.baseline:
        executables["baseline"] = build_candle(args.baseline.resolve(), "baseline")
    executables["candle"] = build_candle(ROOT, "candle")
    executables["cpp"] = OUT / ("cpp" + EXT)
    executables["rust"] = OUT / ("rust" + EXT)
    subprocess.run(["clang++", "-std=c++20", "-O3", "-pthread", HERE / "bench.cpp",
                    "-o", executables["cpp"]], cwd=OUT, check=True)
    subprocess.run(["rustc", "--edition=2024", "-O", HERE / "bench.rs",
                    "-o", executables["rust"]], cwd=OUT, check=True)
    # These two target Candle-specific runtime changes. Do not mix them into
    # the comparison with other languages, which uses identical algorithms.
    extras = {
        "text": (1, 3 * 2048 * sum(map(ord, "烛a😀光"))),
        "team": (args.workers, 256 * sum(i * i for i in range(4096))),
    }
    roots = {"candle": ROOT}
    if args.baseline:
        roots["baseline"] = args.baseline.resolve()
    extra_exes = {(k, lang): build_candle(root, f"{lang}-{k}", f"{k}.candle")
                  for k in extras for lang, root in roots.items()}
    config = OUT / "workers.json"
    config.write_text(json.dumps({"parallel": {"max_workers": args.workers}}))
    env = dict(os.environ, CANDLE_CONFIG=str(config))
    env.pop("CANDLE_GC_STRESS", None)
    counts = [1] if args.workers == 1 else [1, args.workers]
    samples = {(k, w, lang): [] for k in EXPECTED for w in counts for lang in executables}
    samples.update({(k, extras[k][0], lang): [] for k, lang in extra_exes})
    rng = random.Random(1729)
    with (OUT / "timings.csv").open("w", newline="", encoding="utf8") as file:
        writer = csv.writer(file)
        writer.writerow(["round", "kernel", "workers", "language", "ms", "checksum"])
        jobs = list(samples)
        for r in range(args.rounds + 1):
            rng.shuffle(jobs)
            for k, w, lang in jobs:
                if k in extras:
                    cmd = [extra_exes[k, lang]]
                    expected = extras[k][1]
                else:
                    cmd = [executables[lang], k, str(w)]
                    expected = EXPECTED[k]
                start = time.perf_counter_ns()
                value = subprocess.check_output(cmd, cwd=OUT, env=env, timeout=60)
                elapsed = (time.perf_counter_ns() - start) / 1e6
                if int(value) != expected:
                    raise ValueError(f"{lang} {k} workers={w}: got {value!r}")
                if r:
                    samples[k, w, lang].append(elapsed)
                    writer.writerow([r, k, w, lang, elapsed, int(value)])
            file.flush()
    print("Median wall time in ms, including startup, one unmeasured warmup")
    print("kernel      workers", *(f"{name:>10}" for name in executables))
    for k in EXPECTED:
        for w in counts:
            print(f"{k:12} {w:6}", *(f"{statistics.median(samples[k, w, lang]):10.3f}"
                                      for lang in executables))

    for k, name in extra_exes:
        ms = statistics.median(samples[k, extras[k][0], name])
        print(f"Candle {k} ({name}): {ms:.3f} ms")


if __name__ == "__main__":
    main()
