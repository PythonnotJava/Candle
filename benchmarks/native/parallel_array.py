"""Same array, same inputs. Time only the folds, never allocation or initialization."""

import argparse
import json
import math
import os
import subprocess
import tempfile
from pathlib import Path
from statistics import median

ROOT = Path(__file__).resolve().parents[2]


def source(n, workers, native_for):
    slots = [f"part{i}" for i in range(workers)]
    decls = "\n    ".join(f"Box {s} = Box();" for s in slots)
    sections = "\n        ".join(
        f"section {{ {s}.value = subtotal(data, {n * i // workers}, {n * (i + 1) // workers}); }}"
        for i, s in enumerate(slots)
    )
    combine = " + ".join(s + ".value" for s in slots)
    fold = (
        """
    start = now();
    double reduced = 0.0;
    parallel for (int i = 0; i < n; i++) { reduced += data._get_flat(i); }
    print(now() - start);
    print(reduced);
"""
        if native_for
        else ""
    )
    return f"""final class Box {{ double value = 0.0; }}

double subtotal(Array<double> a, int lo, int hi) {{
    double s = 0.0;
    for (int i = lo; i < hi; i++) {{ s += a._get_flat(i); }}
    return s;
}}

int main() {{
    int n = {n};
    print(Parallel.maxWorkers());
    Array<double> data = Array<double>.zeros([n]);
    // Top 24 bits: all partial sums fit in 53 significant bits at 100M items.
    int state = 42;
    for (int i = 0; i < n; i++) {{
        state = (1664525 * state + 1013904223) % 4294967296;
        data._set_flat(i, (state ~/ 256) / 16777216.0);
    }}
    {decls}
    int start = now();
    double serial = subtotal(data, 0, n);
    print(now() - start);
    print(serial);
    start = now();
    parallel {{
        {sections}
    }}
    double sections = {combine};
    print(now() - start);
    print(sections);
    start = now();
    double mapped = Parallel.sumDouble(0, n, lambda (int i) => data._get_flat(i));
    print(now() - start);
    print(mapped);
    {fold}
    start = now();
    double bulk = data.sum();
    print(now() - start);
    print(bulk);
    return 0;
}}
"""


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument(
        "--compiler",
        type=Path,
        default=ROOT / "bin" / ("candlec.exe" if os.name == "nt" else "candlec"),
    )
    ap.add_argument("--size", type=int, default=100_000_000)
    ap.add_argument("--workers", type=int, default=12)
    ap.add_argument("--runs", type=int, default=3)
    ap.add_argument(
        "--legacy", action="store_true", help="omit parallel for on the old compiler"
    )
    args = ap.parse_args()
    if min(args.size, args.workers, args.runs) < 1:
        ap.error("size, workers and runs must be positive")
    names = (
        ["serial", "sections", "sumDouble"]
        + ([] if args.legacy else ["parallel_for"])
        + ["array_sum"]
    )
    times = {name: [] for name in names}
    env = {k: v for k, v in os.environ.items() if not k.startswith("CANDLE_")}
    with tempfile.TemporaryDirectory(prefix="array-fold-") as tmp:
        path = Path(tmp)
        config = path / "candle.json"
        config.write_text(
            json.dumps({"parallel": {"max_workers": args.workers}}), encoding="utf8"
        )
        env["CANDLE_CONFIG"] = str(config)
        file = path / "bench.candle"
        file.write_text(
            source(args.size, args.workers, not args.legacy), encoding="utf8"
        )
        exe = path / ("bench.exe" if os.name == "nt" else "bench")
        subprocess.run(
            [args.compiler.resolve(), "build", file, "--release", "-o", exe],
            env=env,
            cwd=tmp,
            check=True,
            timeout=100,
        )
        for run in range(args.runs):
            lines = subprocess.check_output(
                [exe], env=env, cwd=tmp, timeout=180, text=True
            ).splitlines()
            if len(lines) != 1 + 2 * len(names):
                raise RuntimeError(lines)
            print(f"run={run + 1} n={args.size} limit={lines[0]}", flush=True)
            for j, name in enumerate(names):
                ms = int(lines[1 + 2 * j])
                value = float(lines[2 + 2 * j])
                if not math.isclose(
                    value,
                    float(lines[2]),
                    rel_tol=0.0 if args.size < (1 << 29) else 1e-9,
                ):
                    raise AssertionError((name, value, lines[2]))
                times[name].append(ms)
                print(f"{name}: {ms} ms sum={value}", flush=True)
    print("median_ms", {key: median(v) for key, v in times.items()})


if __name__ == "__main__":
    main()
