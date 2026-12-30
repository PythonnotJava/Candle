"""Browser feature detection, mock grants/denials and optional real WebGPU."""
import argparse
from pathlib import Path
import runpy
import tempfile
from playwright.sync_api import sync_playwright

WEB = runpy.run_path(str(Path(__file__).with_name("test-web.py")))
ROOT = WEB["ROOT"]
TESTS = ROOT / "lib/web/tests"


def suite(browser, compiler, root, threads, gpu):
    cases = {
        "capabilities": (WEB["EXAMPLES"] / "capabilities.candle", "capabilities-ok"),
        "devices": (TESTS / "devices.candle", "devices-ok"),
    }
    if gpu:
        cases["gpu"] = (WEB["EXAMPLES"] / "gpu.candle", "gpu-ok")
    for case, (src, _) in cases.items():
        WEB["run"](compiler, "build", src, "--target", "web", "--release", "--threads",
                   str(threads), "-o", root / case, work=root)
        assert not (root / case / "compute.js").exists()
    for isolated in (True, False):
        with WEB["serving"](root, isolated) as origin:
            for case, (_, expected) in cases.items():
                page = browser.new_page()
                errors = []
                page.on("pageerror", lambda e: errors.append(str(e)))
                if case == "devices":
                    # No physical device access or changes to the user's clipboard.
                    page.add_init_script(path=TESTS / "devices.mock.js")
                try:
                    page.goto(f"{origin}/{case}/")
                    page.wait_for_function("window.Candle && Candle.exitCode !== null", timeout=25000)
                    result = page.evaluate("""() => [
                        Candle.exitCode, document.querySelector('pre').textContent.trim(),
                        Candle.threads, window.actions
                    ]""")
                    assert result[:3] == [0, expected, threads if isolated else 1] and not errors, (case, result, errors)
                    if case == "devices":
                        assert result[3] == [
                            "output.bin", "commit", 9600, "serial", "serial-close",
                            1234, "config1", "interface1", "usb2", "usb-close",
                            "battery_service/battery_level", "disconnect", "stopped",
                        ], result
                    if case == "capabilities":
                        assert page.locator("p").count() == 17
                    print(f"PASS {case} ({result[2]} threads)", flush=True)
                finally:
                    page.close()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--compiler", type=Path, default=ROOT / "bin" / ("candlec" + WEB["EXE"]))
    parser.add_argument("--channel", default="chrome")
    parser.add_argument("--gpu", action="store_true", help="Require a working WebGPU adapter")
    parser.add_argument("--threads", type=int, default=3, choices=range(2, 33))
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="Candle devices ") as tmp, sync_playwright() as pw:
        channel = None if args.channel == "chromium" else args.channel
        browser = pw.chromium.launch(channel=channel, headless=True)
        try:
            suite(browser, args.compiler.resolve(), Path(tmp), args.threads, args.gpu)
        finally:
            browser.close()
