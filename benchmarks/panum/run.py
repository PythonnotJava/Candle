"""Build release binaries and compare verified Panum and parallel workloads."""

import argparse
import csv
import json
import math
import os
from pathlib import Path
import random
import statistics
import subprocess
import time


HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
OUT = ROOT / "build" / "panum-bench"
EXT = ".exe" if os.name == "nt" else ""
N = 1 << 20


def transform(x):
    return math.sqrt(math.sin(math.exp(math.cos(math.exp(math.sin(x))))))


# Per-operation reference, current repeats, baseline repeats. The older
# runtime retains temporary arrays, so bound its memory use with short batches.
# For variance the input mean is 2, giving ((N-1)^2 + (N-1)) / N.
CASES = {
    "matrix": (512**3, 12, 1),
    "map": (N * transform(1), 5, 1),
    "variance": (N - 1, 200, 1),
    "dot": (N, 150, 10),
    "sum": (N, 300, 150),
    "add": (2 * N, 32, 10),
    "transpose": (N, 32, 10),
    "small": (2 * 256, 40000, 200),
    "sections": (N // 8 * math.fsum(transform(i) for i in range(1, 9)), 5, None),
    "library": (N // 8 * math.fsum(transform(i) for i in range(1, 9)), 5, None),
    "reduce": (N + 7, 80, None),
    "team": (256 * sum(i * i for i in range(4096)), 1, 1),
}


def build():
    env = dict(os.environ, CANDLE_ROOT=str(ROOT), CANDLE_LIB=str(ROOT / "pkgs"))
    subprocess.run(["cargo", "build", "--locked", "--release", "-p", "candle-cli",
                    "-p", "candle-runtime"], check=True, cwd=ROOT, env=env)
    compiler = ROOT / "target" / "release" / ("candlec" + EXT)
    for src in (HERE / "bench.candle", HERE / "parallel.candle",
                HERE.parent / "native" / "team.candle"):
        subprocess.run([compiler, "build", src, "--release", "-o", OUT / (src.stem + EXT)],
                       check=True, cwd=ROOT, env=env)


def environment(workers):
    config = OUT / f"workers-{workers}.json"
    config.write_text(json.dumps({"parallel": {"max_workers": workers}}), encoding="utf8")
    env = dict(os.environ, CANDLE_CONFIG=str(config), RAYON_NUM_THREADS=str(workers))
    env.pop("CANDLE_GC_STRESS", None)
    return env


def measure(directory, mode, repeats, env):
    if mode == "team":
        # One invocation includes process startup and all 256 parallel regions.
        start = time.perf_counter_ns()
        output = subprocess.check_output([directory / ("team" + EXT)], cwd=OUT,
                                         env=env, timeout=120)
        elapsed = (time.perf_counter_ns() - start) / 1e6
        checksum = int(output)
    else:
        program = "parallel" if mode in ("sections", "reduce", "library") else "bench"
        output = subprocess.check_output([directory / (program + EXT), mode, str(repeats)],
                                         cwd=OUT, env=env, timeout=120)
        elapsed, checksum = output.split()
        elapsed, checksum = int(elapsed), float(checksum)
    expected = CASES[mode][0] * repeats
    valid = (math.isclose(checksum, expected, rel_tol=1e-10)
             if mode in ("map", "sections", "library") else checksum == expected)
    if not valid or elapsed < 0:
        raise ValueError(f"{directory} {mode} x{repeats}, workers={env['RAYON_NUM_THREADS']}: "
                         f"expected {expected}, got {checksum} in {elapsed} ms")
    return elapsed, checksum


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--rounds", type=int, default=5)
    parser.add_argument("--workers", type=int, default=8)
    parser.add_argument("--baseline-bin", type=Path, help="directory with old bench and team binaries")
    args = parser.parse_args()
    if args.rounds < 1 or args.workers < 1:
        parser.error("workers and rounds must be positive")
    directories = {"current": OUT}
    if args.baseline_bin:
        baseline = args.baseline_bin.resolve()
        if baseline == OUT or not all((baseline / (name + EXT)).is_file() for name in ("bench", "team")):
            parser.error("--baseline-bin requires a separate directory containing bench and team")
        directories["baseline"] = baseline
    OUT.mkdir(parents=True, exist_ok=True)
    build()
    envs = {w: environment(w) for w in sorted({1, args.workers})}
    samples = {}
    for mode, (_, current, old) in CASES.items():
        if args.baseline_bin and old is not None:
            samples[mode, "baseline", args.workers, old] = []
        for workers in envs:
            samples[mode, "current", workers, current] = []
    jobs = list(samples)
    rng = random.Random(1729)
    with (OUT / "timings.csv").open("w", newline="", encoding="utf8") as file:
        writer = csv.writer(file)
        writer.writerow(["round", "mode", "variant", "workers", "reps", "batch_ms", "ms", "checksum"])
        for r in range(args.rounds + 1):
            rng.shuffle(jobs)
            for job in jobs:
                mode, variant, workers, repeats = job
                elapsed, checksum = measure(directories[variant], mode, repeats, envs[workers])
                if r:
                    ms = elapsed / repeats
                    samples[job].append(ms)
                    writer.writerow([r, *job, elapsed, ms, checksum])
            file.flush()
            print("Warmup complete" if not r else f"Round {r}/{args.rounds} complete", flush=True)

    print("Median ms per operation (team includes startup and 256 parallel regions)")
    print("mode       variant   workers    reps    batch ms            ms")
    for (mode, variant, workers, repeats), times in samples.items():
        ms = statistics.median(times)
        print(f"{mode:10} {variant:10} {workers:6} {repeats:7} {ms * repeats:11.3f} {ms:13.6f}")


if __name__ == "__main__":
    main()
