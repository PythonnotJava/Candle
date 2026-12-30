"""Exercise independent compute Workers, cancellation and cooperative GC in Chromium."""
import argparse
from pathlib import Path
import runpy
import tempfile

from playwright.sync_api import sync_playwright


WEB = runpy.run_path(str(Path(__file__).with_name("test-web.py")))
ROOT = WEB["ROOT"]
EXAMPLES = WEB["EXAMPLES"]
run = WEB["run"]
serving = WEB["serving"]

BOUNDARIES = r"""
import web;

int identity(int n) { return n; }
double floatOp(double n) { return n; }
int fails(int n) {
    if (n == 42) { throw StateError("worker failed intentionally"); }
    return n;
}
int workers() { return Parallel.maxWorkers(); }
int work(int n) {
    int total = 0;
    parallel for (int i = 0; i < n; i++) { total += i; }
    return total;
}

Future<int> main() async {
    List<int> empty = [];
    Future<int> a = Web.compute("identity", [-9007199254740993]);
    Future<int> b = Web.compute("workers", empty);
    int wide = await a;
    int count = await b;
    if (wide != -9007199254740993 || count != Parallel.maxWorkers()) { return 1; }
    if (Web.cancelCompute(a)) { return 2; }

    // The event loop must be available to cancel a running computation.
    Future<int> job = Web.compute("work", [300000000], timeoutMs:5000);
    Web.setTimeout(10, lambda () { Web.cancelCompute(job); });
    int caught = 0;
    try { int unused = await job; }
    catch (StateError e) { if (e.message.contains("cancelled")) { caught++; } }
    if (Web.cancelCompute(job)) { return 3; }

    try { int unused = await Web.compute("work", [300000000], timeoutMs:1); }
    catch (StateError e) { if (e.message.contains("timeout")) { caught++; } }
    try { int unused = await Web.compute("identity", [42], timeoutMs:-1); }
    catch (StateError e) { if (e.message.contains("timeout")) { caught++; } }
    try { int unused = await Web.compute("identity", [1,2]); }
    catch (StateError e) { if (e.message.contains("expected 1")) { caught++; } }
    try { int unused = await Web.compute("constructor", [1]); }
    catch (StateError e) { if (e.message.contains("--export")) { caught++; } }
    try { int unused = await Web.compute("floatOp", [1]); }
    catch (StateError e) { if (e.message.contains("int return")) { caught++; } }
    try { int unused = await Web.compute("fails", [42]); }
    catch (StateError e) { if (e.message.contains("worker failed intentionally")) { caught++; } }
    if (caught != 7) { print(caught); return 4; }
    int again = await Web.compute("identity", [19], timeoutMs:0);
    if (again != 19) { return 5; }
    print("compute-bounds-ok");
    return 0;
}
"""


def compiler_cases(compiler, root):
    src = root / "worker_types.candle"
    rejects = (
        ("int one(int n) {return n;}", "one, []", "expects 1 arguments"),
        ("int one(int n) {return n;}", 'one, ["bad"]', "expected `int`"),
        ("Future<int> read() async {return 1;}", "read, []", "synchronous top-level"),
        ("", "lambda (int n) => n, [1]", "top-level function"),
        ("Element echo(Element e) {return e;}", "echo, [document.body]", "value"),
    )
    for definition, call, diagnostic in rejects:
        src.write_text(f"import web;\n{definition}\nint main() {{Web.compute({call});return 0;}}", encoding="utf-8")
        output = run(compiler, "check", src, work=root, success=False)
        assert diagnostic in output, (call, output)
    src.write_text("""
        import web;
        int one(int n) {return n;}
        Future<int> unused() {return Web.compute(one,[1]);}
        int main() {return 0;}
    """, encoding="utf-8")
    out = root / "unused"
    run(compiler, "build", src, "--target", "web", "--release", "-o", out, work=root)
    html = (out / "index.html").read_text(encoding="utf-8")
    assert not (out / "compute.js").exists()
    assert "Module.cwPool =" not in html and "Module.cwDevices =" not in html
    assert "candleWorkerEntry" not in html
    print("PASS compile-time diagnostics and unused worker removal", flush=True)


def suite(browser, compiler, root, threads):
    compiler_cases(compiler, root)
    cases = {
        "compute": ("compute-ok", "sumRange,keepInt"),
        "compute_typed": ("typed-compute-ok", None),
        "complex": ("complex-ok", None),
        "growth": ("growth-ok", None),
        "jobs": ("jobs-ok", None),
        "boundaries": ("compute-bounds-ok", "identity,floatOp,fails,workers,work"),
        "parallel_gc": ("parallel-gc-batches-ok", None),
        "parallel_recovery": ("parallel-recovery-ok", None),
        "panum_regression": ("panum ok", None),
    }
    source = root / "boundaries.candle"
    source.write_text(BOUNDARIES, encoding="utf-8")
    for case, (_, exports) in cases.items():
        src = source if case == "boundaries" else EXAMPLES / (case + ".candle")
        if case in ("complex", "jobs", "growth"):
            src = ROOT / "lib/web/tests" / (case + ".candle")
        if case == "panum_regression":
            src = ROOT / "examples" / "panum_regression.candle"
        flags = ["--export", exports] if exports else []
        run(compiler, "build", src, "--target", "web", "--release", "--threads", str(threads),
            *flags, "-o", root / case, work=root)
        assert (root / case / "compute.js").is_file() == (bool(exports) or case in ("compute_typed","complex","jobs","growth")), case

    for isolated in (True, False):
        with serving(root, isolated) as origin:
            for case, (output, exports) in cases.items():
                page = browser.new_page()
                errors = []
                workers = []
                page.on("pageerror", lambda err: errors.append(str(err)))
                page.on("worker", lambda worker: workers.append(worker.url))
                page.add_init_script("""
                  addEventListener("candle:init", () => {
                    window.initialBytes = Candle.module.HEAPU8.buffer.byteLength;
                  });
                """)
                try:
                    page.goto(f"{origin}/{case}/", timeout=20000)
                    page.wait_for_function("window.Candle && Candle.exitCode !== null", timeout=20000)
                    result = page.evaluate("""() => ({
                        exit: Candle.exitCode,
                        threads: Candle.threads,
                        output: document.getElementById("candle-output").textContent.trim(),
                        jobs: Candle.module.cwComputeJobs?.size ?? 0,
                        participants: Candle.module._candle_web_worker_count?.() ?? 0,
                        initial: window.initialBytes,
                        bytes: Candle.module.HEAPU8.buffer.byteLength
                    })""")
                    expected = threads if isolated else 1
                    assert not errors and not result["exit"], (case, result, errors)
                    assert result["threads"] == expected and result["output"] == output, (case, result)
                    assert result["jobs"] == 0, (case, result)
                    if case in ("compute_typed","complex","jobs","growth"):
                        # Generated worker bridges are private to the page scheduler.
                        assert page.evaluate("Object.keys(Candle.exports)") == []
                        count = sum(path.endswith("/compute.js") for path in workers)
                        assert count >= 1, (case, workers)
                        if case == "complex":
                            assert count == 1, "a successful sequential job should reuse its worker"
                    if exports:
                        assert any(path.endswith("/compute.js") for path in workers), (case, workers)
                    if case == "compute":
                        assert page.locator("p").inner_text() == "sum = 499999500000"
                    if case == "parallel_gc":
                        # A single region allocates 160 MiB of transient buffers.
                        # All ranks do actual work. The heap should not grow.
                        assert result["participants"] == expected - 1, result
                        assert result["bytes"] == result["initial"] < 160 * 1024 * 1024, result
                    unit = "thread" if expected == 1 else "threads"
                    print(f"PASS {case} ({expected} {unit}, {result['bytes'] >> 20} MiB Wasm memory)",
                          flush=True)
                finally:
                    page.close()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--compiler", type=Path, default=ROOT / "bin" / ("candlec" + WEB["EXE"]))
    parser.add_argument("--channel", default="chrome", help="chrome, msedge, or chromium")
    parser.add_argument("--threads", type=int, default=4, choices=range(2, 33))
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="Candle compute ") as directory, sync_playwright() as pw:
        channel = None if args.channel == "chromium" else args.channel
        browser = pw.chromium.launch(channel=channel, headless=True)
        try:
            suite(browser, args.compiler.resolve(), Path(directory), args.threads)
        finally:
            browser.close()


if __name__ == "__main__":
    main()
