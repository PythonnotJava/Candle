"""Check native list aliasing, bounds and exception handling in both profiles.

Pass --baseline PATH/TO/OTHER/bin/candlec to compare release timings.
Each compiler must be installed with its matching runtime archive.
"""
import argparse
import os
from pathlib import Path
from statistics import median
import subprocess
from tempfile import TemporaryDirectory
from time import perf_counter

ROOT = Path(__file__).resolve().parents[1]
EXE = ".exe" if os.name == "nt" else ""
SOURCE = """
int at(List<int> values, int i) { return values[i]; }
int readThrough(List<int> values, int i) { return at(values, i); }
int protectedRead(List<int> values, List<String> live) {
    int result = 0;
    try {
        result = readThrough(values, values.length);
    } catch (RangeError e) {
        live[0] = live[0] + "-caught";
    } final {
        live[0] = live[0] + "-cleanup";
    }
    return result;
}
void grow(List<int> values) {
    for (int i = 0; i < 2048; i++) { values.add(i); }
}
int acrossCall(List<int> a, List<int> b) {
    int head = a[0];
    grow(b);
    return head + a[a.length - 1];
}
int shareList(List<int> a, List<int> b) {
    int total = 0;
    for (int i=0; i<32768; i++) {
        a.add(i);
        b[i] = b[i] + 1;
        total += a[i];
    }
    return total;
}
int main() {
    List<int> values = [];
    print(shareList(values, values));
    print(values.remove(1));
    print(values[0]);
    int caught = 0;
    try { print(values[-1]); } catch (RangeError e) { caught++; }
    try { print(at(values, values.length)); } catch (RangeError e) { caught++; }
    try { print(at(values, -1)); } catch (RangeError e) { caught++; }
    print(caught);
    print(values[values.length - 1]);
    List<String> texts = ["first", "second"];
    texts[0] = texts[1];
    print(texts[0]);
    List<bool> flags = [true, false];
    flags[1] = flags[0];
    print(flags[1]);
    protectedRead(values, texts);
    print(texts[0]);
    List<int> small = [1];
    print(acrossCall(small, small));
    return 0;
}
"""


def compile_case(compiler, path, release, name):
    env = dict(os.environ)
    env.pop("CANDLE_ROOT", None)
    exe = path.parent / (name + EXE)
    flags = ["--release"] if release else []
    subprocess.run([compiler.resolve(), "build", path, *flags, "-o", exe],
                   cwd=path.parent, env=env, check=True, timeout=120)
    return exe


def benchmark(work, args):
    path = work / "kernels.candle"
    path.write_bytes((ROOT / "benchmarks/native/list_kernels.candle").read_bytes())
    before = compile_case(args.baseline, path, True, "before")
    after = compile_case(args.compiler, path, True, "after")
    for kernel in ("scale", "update", "scatter"):
        runs = {before: [], after: []}
        outputs = set()
        for trial in range(1 + args.repeats):
            for exe in ([before, after] if trial % 2 else [after, before]):
                start = perf_counter()
                outputs.add(subprocess.check_output([exe, kernel], timeout=60).strip())
                elapsed = 1000 * (perf_counter() - start)
                if trial:
                    runs[exe].append(elapsed)
        assert len(outputs) == 1, (kernel, outputs)
        old, new = median(runs[before]), median(runs[after])
        print(f"{kernel:10} {old:8.1f} ms -> {new:8.1f} ms  {old/new:.2f}x  {outputs.pop().decode()}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--compiler", type=Path, default=ROOT / "bin" / ("candlec" + EXE))
    parser.add_argument("--baseline", type=Path)
    parser.add_argument("--repeats", type=int, default=5)
    args = parser.parse_args()
    if args.repeats < 1:
        parser.error("--repeats must be positive")
    with TemporaryDirectory() as directory:
        work = Path(directory)
        path = work / "check.candle"
        path.write_text(SOURCE, encoding="utf-8")
        for release in (False, True):
            exe = compile_case(args.compiler, path, release, "release_test" if release else "debug_test")
            expected = ["536887296", "true", "2", "3", "32768", "second", "true",
                        "second-caught-cleanup", "2048"]
            for stress in ("0", "1"):
                env = dict(os.environ, CANDLE_GC_STRESS=stress)
                lines = subprocess.check_output([exe], env=env, timeout=30).decode().splitlines()
                assert lines == expected, (release, stress, lines)
        if args.baseline:
            benchmark(work, args)


if __name__ == "__main__":
    main()
