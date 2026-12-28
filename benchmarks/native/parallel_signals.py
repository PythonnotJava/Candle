"""Check dynamic signal/delay scheduling, join timing and computing throughput."""
import argparse
from collections import Counter
import json
import math
import os
from pathlib import Path
from statistics import median
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
EXT = ".exe" if os.name == "nt" else ""
DEMO = ROOT / "examples" / "parallel_signal_demo.candle"
MESSAGES = [
    "producer: doing work",
    "producer: signal sent",
    "producer: continue after signal",
    "consumer1: triggered by ready",
    "consumer2: triggered by ready",
    "consumer3: no-ban!",
]


def check_output(lines):
    if Counter(lines) != Counter(MESSAGES):
        raise AssertionError(lines)
    p, signal, tail, a, b, _ = [lines.index(s) for s in MESSAGES]
    if not (p < signal < min(tail, a, b)):
        raise AssertionError(lines)


def timing(lines):
    workers, *numbers = map(int, lines)
    if len(numbers) != 20:
        raise AssertionError(lines)
    for row in (numbers[:10], numbers[10:]):
        p, signal, tail, a, a_end, b, b_end, c, c_end, join = row
        if not (0 <= p <= signal <= min(tail, a, b) and tail <= join
                and a <= a_end <= join and b <= b_end <= join and c <= c_end <= join):
            raise AssertionError(row)
    return workers, numbers


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--compiler", type=Path, default=ROOT / "bin" / ("candlec" + EXT))
    parser.add_argument("--runs", type=int, default=7)
    parser.add_argument("--prints", type=int, default=100)
    args = parser.parse_args()
    if min(args.runs, args.prints) < 1:
        parser.error("counts must be positive")
    compiler = args.compiler.resolve()
    env = dict(os.environ)
    env.pop("CANDLE_GC_STRESS", None)

    with tempfile.TemporaryDirectory(prefix="candle-signals-") as tmp:
        work = Path(tmp)

        def run(*cmd, workers=0, stress=False):
            config = work / f"workers-{workers}.json"
            if not config.exists():
                config.write_text(json.dumps({"parallel": {"max_workers": workers}}), encoding="utf-8")
            options = {**env, "CANDLE_CONFIG": str(config)}
            if stress:
                options["CANDLE_GC_STRESS"] = "1"
            result = subprocess.run(cmd, cwd=work, env=options, timeout=90,
                                    capture_output=True, encoding="utf-8", errors="replace")
            if result.returncode:
                raise AssertionError((cmd, result.returncode, result.stdout, result.stderr[-1500:]))
            return result.stdout.splitlines()

        def build(source):
            exe = work / (source.stem + EXT)
            run(compiler, "build", source, "--release", "-o", exe)
            return exe

        check_output(run(compiler, "run", DEMO, "--backend", "interpreter"))
        demo = build(DEMO)
        orders = Counter()
        for i in range(args.prints):
            lines = run(demo, stress=i % 2 == 1)
            check_output(lines)
            orders[tuple(lines)] += 1
        print(f"PASS {args.prints} native runs including {args.prints // 2} GC stress, "
              f"{len(orders)} distinct output orders")
        print("Example output", *orders.most_common(1)[0][0], sep="\n")

        failure = ROOT / "examples" / "parallel_section_exception.candle"
        if (run(build(failure), stress=True) != ["failed"]
                or run(compiler, "run", failure, "--backend", "interpreter") != ["failed"]):
            raise AssertionError("failed signal must not start its consumers")
        print("PASS failed producer skips consumers")

        graph = ROOT / "examples" / "parallel_signal_graph.candle"
        executable = build(graph)
        if run(compiler, "run", graph, "--backend", "interpreter") != ["signal-graph-ok"]:
            raise AssertionError("interpreter graph failed")
        for cap in (1, 2, 0):
            for stress in (False, True):
                if run(executable, workers=cap, stress=stress) != ["signal-graph-ok"]:
                    raise AssertionError(("nested sections", cap, stress))
        print("PASS nested signals, multiple dependencies, repeated joins and captures")

        probe = HERE / "signal_timing.candle"
        timed = build(probe)
        for label, native, cap in [("interpreter", False, 1), ("native", True, 1), ("native", True, 0)]:
            samples = []
            for _ in range(3):
                lines = (run(timed, workers=cap) if native else
                         run(compiler, "run", probe, "--backend", "interpreter"))
                workers, numbers = timing(lines)
                samples.append(numbers)
            row = list(map(median, zip(*samples)))
            for ms, data in [(70, row[:10]), (240, row[10:])]:
                p, signal, tail, a, a_end, b, b_end, c, c_end, join = data
                # With a free team, neither the 100 ms producer tail nor the
                # slow independent task should hold back either consumer.
                if native and workers >= 4 and max(a, b) >= tail:
                    raise AssertionError(("consumers blocked by producer tail", data))
                if native and workers >= 4 and ms == 240 and max(a, b) >= c_end:
                    raise AssertionError(("unrelated section delayed consumers", data))
                print(f"{label} cap={workers} independent={ms} ms: "
                      f"producer={p}/{signal}/{tail} c1={a}-{a_end} c2={b}-{b_end} "
                      f"c3={c}-{c_end} join={join}")

        cpu = build(HERE / "signal_compute.candle")
        baseline = None
        samples = {1: [], 2: [], 0: []}
        effective = {}
        for i in range(args.runs + 1):
            # Alternate caps, discard one warmup, and compare all five results.
            caps = list(samples)
            for cap in caps[i % 3:] + caps[:i % 3]:
                workers, ms, *values = run(cpu, workers=cap)
                effective[cap] = int(workers)
                if len(values) != 5 or not all(math.isfinite(float(x)) for x in values):
                    raise AssertionError(values)
                if baseline is None:
                    baseline = values
                if values != baseline or (cap and int(workers) > cap):
                    raise AssertionError((cap, workers, values, baseline))
                if i:
                    samples[cap].append(int(ms))
        for cap, times in samples.items():
            elapsed = median(times)
            speed = median(samples[1]) / elapsed if elapsed else float("nan")
            print(f"compute cap={effective[cap]} median={elapsed} ms speedup={speed:.2f}x {times}")


if __name__ == "__main__":
    main()
