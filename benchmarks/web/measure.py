"""Build and measure three Web deployments with Chrome. Requires Playwright and psutil."""
import argparse
import gzip
import json
from pathlib import Path
import runpy
import statistics
import subprocess
import tempfile
import time

import psutil
from playwright.sync_api import sync_playwright

ROOT = Path(__file__).resolve().parents[2]
serving = runpy.run_path(str(ROOT / 'scripts/test-web.py'))["serving"]
CASES = dict(dom=1, showcase=4, compute_typed=4)


def sample(pw, url):
    # Use one new browser per page. Count private resident memory across
    # renderers, including dedicated Workers but excluding browser and GPU.
    browser = pw.chromium.launch(channel="chrome", headless=True)
    try:
        page = browser.new_page()
        errors = []
        page.on("pageerror", lambda e: errors.append(str(e)))
        page.add_init_script("addEventListener('candle:init',()=>Candle.done.then(()=>window.doneAt=performance.now()))")
        page.goto(url)
        page.wait_for_function("window.doneAt && Candle.exitCode !== null")
        page.wait_for_timeout(180)
        assert not errors and page.evaluate("Candle.exitCode") == 0, errors
        snapshot = page.evaluate("""() => ({
            ready_ms: window.doneAt,
            page_wasm_mib: Candle.module.cwHeap().buffer.byteLength / 1048576
        })""")
        info = browser.new_browser_cdp_session().send("SystemInfo.getProcessInfo")
        processes = [psutil.Process(p["id"]) for p in info["processInfo"] if p["type"] == "renderer"]
        snapshot["renderers"] = len(processes)
        snapshot["private_resident_mib"] = sum(p.memory_full_info().uss for p in processes) / 1048576
        snapshot["workers"] = len(page.workers)
        return snapshot
    finally:
        browser.close()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--compiler", type=Path, default=ROOT / "bin/candlec.exe")
    parser.add_argument("--baseline", type=Path, help="Alternate between this compiler and --compiler")
    parser.add_argument("--report", type=Path, required=True)
    parser.add_argument("--runs", type=int, default=5)
    options = parser.parse_args()
    compilers = {"current": options.compiler.resolve()}
    if options.baseline:
        compilers["baseline"] = options.baseline.resolve()
    result = {k: {"compiler_bytes": cc.stat().st_size} for k, cc in compilers.items()}
    with tempfile.TemporaryDirectory(prefix="Candle performance ") as tmp, sync_playwright() as pw:
        root = Path(tmp)
        with serving(root, True) as host:
            for name, threads in CASES.items():
                builds = {k: [] for k in compilers}
                samples = {k: [] for k in compilers}
                order = list(compilers)
                for i in range(options.runs + 1):
                    order.reverse()
                    for key in order:
                        target = root / (key + name)
                        cmd = [compilers[key], "build", ROOT / f"examples/web/{name}.candle", "--release",
                               "--target", "web", "--threads", str(threads), "-o", target]
                        start = time.perf_counter()
                        subprocess.run(cmd, check=True, cwd=root, stdout=subprocess.DEVNULL)
                        if i:
                            builds[key].append((time.perf_counter()-start)*1000)
                for _ in range(options.runs):
                    order.reverse()
                    for key in order:
                        samples[key].append(sample(pw, f"{host}/{key}{name}/"))
                for key in compilers:
                    target = root / (key + name)
                    metrics = {k: round(statistics.median(s[k] for s in samples[key]), 3)
                               for k in samples[key][0]}
                    files = {f.name: f.stat().st_size for f in target.iterdir()}
                    metrics.update(build_ms=round(statistics.median(builds[key]), 3),
                                   deploy_bytes=sum(files.values()),
                                   gzip_bytes=sum(len(gzip.compress(f.read_bytes(), mtime=0))
                                                  for f in target.iterdir()))
                    result[key][name] = dict(median=metrics, files=files, build_ms=builds[key],
                                             samples=samples[key])
                    print(key, name, metrics, flush=True)
    options.report.parent.mkdir(exist_ok=True,parents=True)
    options.report.write_text(json.dumps(result,indent=2), encoding="utf-8")


if __name__ == "__main__":
    main()
