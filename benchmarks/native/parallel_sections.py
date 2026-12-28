"""Fixed-work benchmark for plain parallel sections, with no signals or delays."""
import argparse
import json
import math
import os
from pathlib import Path
from statistics import median
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[2]
EXT = ".exe" if os.name == "nt" else ""
WIDTHS = (1, 2, 4, 8, 16)
JOBS = 16
STEPS = 6_000_000


def source(width, empty_runs):
    # Every build evaluates the same sixteen independent numeric trajectories.
    # Give each one its own destination and print all results after the join.
    tasks = [f"out{i}.value = simulate(0.{i + 10});" for i in range(JOBS)]
    declarations = "\n    ".join(f"Sample out{i} = Sample();" for i in range(JOBS))
    results = "\n    ".join(f"print(out{i}.value);" for i in range(JOBS))
    if width:
        size = JOBS // width
        chunks = ["section { " + " ".join(tasks[i:i + size]) + " }"
                  for i in range(0, JOBS, size)]
        body = "parallel {\n        " + "\n        ".join(chunks) + "\n    }"
        empty = "parallel { " + "section {} " * width + "}"
    else:
        body = "\n    ".join(tasks)
        empty = ""
    return f"""final class Sample {{ double value = 0.0; }}

double simulate(double x) {{
    for (int step = 0; step < {STEPS}; step++) {{
        x = 3.91 * x * (1.0 - x);
    }}
    return x;
}}

int main() {{
    {declarations}
    print(Parallel.maxWorkers());
    int start = now();
    {body}
    print(now() - start);
    {results}
    int before = now();
    for (int i = 0; i < {empty_runs}; i++) {{
        {empty}
    }}
    print(now() - before);
    return 0;
}}
"""


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--compiler", type=Path, default=ROOT / "bin" / ("candlec" + EXT))
    parser.add_argument("--runs", type=int, default=7)
    parser.add_argument("--empty-runs", type=int, default=2000)
    args = parser.parse_args()
    if args.runs < 1 or args.empty_runs < 1:
        parser.error("run counts must be positive")
    compiler = args.compiler.resolve()
    env = dict(os.environ)
    env.pop("CANDLE_GC_STRESS", None)
    with tempfile.TemporaryDirectory(prefix="candle-plain-") as tmp:
        work = Path(tmp)

        def run(*cmd, cap=0):
            config = work / f"cap{cap}.json"
            if not config.exists():
                config.write_text(json.dumps({"parallel": {"max_workers": cap}}), encoding="utf-8")
            proc = subprocess.run(cmd, cwd=work, env={**env, "CANDLE_CONFIG": str(config)},
                                  timeout=90, capture_output=True, encoding="utf-8", errors="replace")
            if proc.returncode:
                raise AssertionError((cmd, proc.returncode, proc.stdout, proc.stderr[-1600:]))
            return proc.stdout.splitlines()

        executables = {}
        for width in (0, *WIDTHS):
            path = work / f"sections{width}.candle"
            path.write_text(source(width, args.empty_runs), encoding="utf-8")
            exe = work / (path.stem + EXT)
            run(compiler, "build", path, "--release", "-o", exe)
            executables[width] = exe
        # First sweep width with no artificial cap, then hold 16 sections
        # fixed while changing only the runtime's maximum number of workers.
        cases = [(width, 0) for width in (0, *WIDTHS)] + [(JOBS, cap) for cap in WIDTHS]
        timings = {case: [] for case in cases}
        empty = {case: [] for case in cases}
        limits = {}
        baseline = None
        for i in range(args.runs + 1):
            offset = (i * 3) % len(cases)
            for case in cases[offset:] + cases[:offset]:
                width, cap = case
                limit, ms, *values, empty_ms = run(executables[width], cap=cap)
                limits[case] = int(limit)
                if cap and limits[case] > cap:
                    raise AssertionError((case, limit))
                if len(values) != JOBS or not all(0 < float(s) < 1 for s in values):
                    raise AssertionError(values)
                if baseline is None:
                    baseline = values
                if values != baseline:
                    raise AssertionError((case, values, baseline))
                if i:
                    timings[case].append(int(ms))
                    empty[case].append(int(empty_ms) * 1000 / args.empty_runs)
        ref = median(timings[(0, 0)])
        print(f"PASS {JOBS} results per run, {JOBS * STEPS} iterations, {args.runs} measured runs")
        print("sections cap actual_limit median_ms speedup empty_us samples_ms")
        for case in cases:
            width, cap = case
            elapsed = median(timings[case])
            speed = ref / elapsed if elapsed else math.nan
            overhead = "-"
            if width:
                cost = median(empty[case])
                overhead = f"{cost:.2f}" if cost else f"<{1000 / args.empty_runs:.2f}"
            print(width or "serial", cap or "auto", limits[case], elapsed,
                  f"{speed:.2f}x", overhead, timings[case])


if __name__ == "__main__":
    main()
