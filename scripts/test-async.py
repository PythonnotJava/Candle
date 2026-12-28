"""Offline async/await regression suite for an installed or development compiler."""
import argparse
import os
from pathlib import Path
from statistics import median
import subprocess
import tempfile


ROOT = Path(__file__).resolve().parents[1]
EXT = ".exe" if os.name == "nt" else ""
CASES = {
    "async_exceptions": (42, ""),
    "async_stream": (42, "cleanup\n"),
    "continue_await_for": (0, "cleanup\n"),
    "future_delayed": (42, "before\nafter\n"),
    "async_await": (0, "你好，Candle！\n42\nasync-await-ok\n"),
    "async_stream_lifecycle": (0, "stream-cleanup-ok\n"),
    "async_scheduler": (0, "ready startA startB endA endB\nasync-scheduler-ok\n"),
    "async_interleaving": (0, "RAB!ABAB\n"),
    "async_expressions": (0, "20\n42\n"),
    "async_fanout": (0, "8128\n"),
}
INVALID = {
    "outside": ("int main() { return await Future.delayed(Duration()); }", "S0105"),
    "not_future": ("Future<int> main() async { return await 42; }", "S0110"),
    "wrong_return": ("int wrong() async { return 1; } int main() { return 0; }", "S0101"),
    "duplicate": ("int main() { Duration d = Duration(days: 1, days: 2); return 0; }",
                  "provided more than once"),
    "unknown": ("int main() { Duration d = Duration(typo: 1); return 0; }",
                "no parameter named"),
    "fallthrough": ("Future<int> main() async { try { await Future.delayed(Duration()); }"
                    " final { print(1); } }", "S0004"),
}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--compiler", type=Path, default=ROOT / "bin" / ("candlec" + EXT))
    parser.add_argument("--debug", action="store_true")
    args = parser.parse_args()
    compiler = args.compiler.resolve()
    profile = "--debug" if args.debug else "--release"
    env = os.environ.copy()
    env.pop("CANDLE_GC_STRESS", None)

    def run(cmd, *, code=0, stress=False, timeout=20):
        result = subprocess.run(cmd, cwd=work, timeout=timeout, capture_output=True,
                                encoding="utf-8", errors="replace",
                                env={**env, "CANDLE_GC_STRESS": "1"} if stress else env)
        if result.returncode != code:
            raise AssertionError((cmd, result.returncode, result.stdout, result.stderr[-1800:]))
        return result

    def commands(name, source=None):
        src = ROOT / "examples" / (name + ".candle")
        if source is not None:
            src = work / (name + ".candle")
            src.write_text(source, encoding="utf-8")
        exe = work / (name + EXT)
        run([compiler, "build", src, profile, "-o", exe], timeout=240)
        return [compiler, "run", src, "--backend", "interpreter"], [exe]

    with tempfile.TemporaryDirectory(prefix="candle-async-") as tmp:
        work = Path(tmp)
        # A temporary object held only by the suspended expression must be
        # traced even when its slot is outside the 64-bit frame reference mask.
        locals_ = "\n".join(f"int v{i} = {i};" for i in range(65))
        wide = """
final class Box { String text = "abc"; }
String read(Box b, int n) { return b.text; }
Future<int> change() async {
    await Future.delayed(Duration());
    Box different = Box();
    different.text = "new";
    return 1;
}
Future<int> main() async {
    LOCALS
    print(read(Box(), await change()));
    return 0;
}
""".replace("LOCALS", locals_)
        cases = {**CASES, "wide_frame": (0, "abc\n")}
        for name, (exit_code, output) in cases.items():
            interpreter, native = commands(name, wide if name == "wide_frame" else None)
            runs = [("native", native, False), ("GC stress", native, True),
                    ("interpreter", interpreter, False)]
            for backend, cmd, stress in runs:
                actual = run(cmd, code=exit_code, stress=stress).stdout
                if actual != output:
                    raise AssertionError((name, backend, actual, output))
            print("PASS", name, ", ".join(label for label, _, _ in runs))

        for name, (source, diagnostic) in INVALID.items():
            path = work / (name + ".candle")
            path.write_text(source, encoding="utf-8")
            error = run([compiler, "check", path], code=1).stderr
            if diagnostic not in error:
                raise AssertionError((name, diagnostic, error))
        print("PASS", len(INVALID), "invalid programs")

        for backend, cmd in zip(("interpreter", "native"), commands("async_timers")):
            # The program times only the timer operations, excluding compilation
            # and process startup. Medians tolerate an occasional scheduling delay.
            samples = [tuple(map(int, run(cmd).stdout.splitlines())) for _ in range(3)]
            created, together, sequential, launched, tasks = map(median, zip(*samples))
            if not (0 <= created < 90 and 0 <= launched < 90 and sequential >= 190
                    and 95 <= together < sequential * 0.85 and 95 <= tasks < sequential * 0.85):
                raise AssertionError((backend, "unexpected timer overlap (ms)", samples))
            print(f"PASS {backend} timers (ms) create={created} together={together} "
                  f"sequential={sequential} launch={launched} tasks={tasks}")


if __name__ == "__main__":
    main()
