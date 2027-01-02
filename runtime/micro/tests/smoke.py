"""Run regression tests without a device. Never open a serial port or flash."""

from pathlib import Path
import argparse, subprocess

root = Path(__file__).resolve().parents[1]
parser = argparse.ArgumentParser()
parser.add_argument("--arm", action="store_true")
parser.add_argument("--esp", action="store_true")
args = parser.parse_args()
count = 0


def test(command, source, board, expected, fail=False):
    global count
    argv = [root / "bin/candlem.exe", command, source, "-b", board]
    p = subprocess.run(argv, cwd=root, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    text = p.stdout.decode("utf-8", "replace")
    if bool(p.returncode) != fail or expected not in text:
        raise AssertionError((argv, text[-1600:]))
    count += 1
    print("OK", board, source, expected, flush=True)


for path, match in [
    ("examples/async.candle", "timers-ok"),
    ("tests/parallel.candle", "4950"),
    ("tests/bytes.candle", "typed-data-ok"),
    ("tests/fixed.candle", "fixed-ok"),
    ("tests/stress.candle", "stress-ok"),
]:
    test("run", path, "host", match)
test("check", "tests/bare/reject.candle", "stm32f103c6", "bare profile", True)
test("check", "tests/consumer", "host", "architectures", True)
test("check", "examples/flow", "stm32f103c8", "peripherals", True)
test("check", "tests/undocumented.candle", "esp32c3", "leading ///", True)
test("check", "examples/device_tools/SKILL.md", "esp32c3", "fibonacci")
test("check", "examples/flow", "esp32c3", "metrics")
if args.arm:
    for path, board, match in [
        ("examples/async.candle", "stm32f103c6", "timers-ok"),
        ("tests/bare", "stm32f103c6", "bare-rom-ok"),
        ("tests/bytes.candle", "stm32f103c8", "typed-data-ok"),
        ("tests/fixed.candle", "stm32f103c8", "fixed-ok"),
        ("tests/consumer", "stm32f103c6", "465"),
    ]:
        test("simulate", path, board, match)
    test("simulate", "examples/device_tools", "stm32f103c6", "MCP dispatch ready")
if args.esp:
    test("simulate", "examples/async.candle", "esp32c3", "timers-ok")
    test("simulate", "tests/consumer", "esp32c3", "465")
    test("simulate", "tests/stress.candle", "esp32c3", "stress-ok")
    test("simulate", "examples/device_tools", "esp32c3", "MCP dispatch ready")
    test("build", "examples/flow", "esp32c3", "Built")
print(count, "checks passed")
