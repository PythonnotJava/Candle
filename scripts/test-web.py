"""Exercise a real browser, both Web targets and the installed Candle Wasm host."""
import argparse
from contextlib import contextmanager
import os
from pathlib import Path
import runpy
import shutil
import subprocess
import tempfile
from threading import Thread

from playwright.sync_api import sync_playwright

ROOT = Path(__file__).resolve().parents[1]
EXE = ".exe" if os.name == "nt" else ""
EXAMPLES = ROOT / "examples" / "web"
ASYNC = runpy.run_path(str(ROOT / "scripts/test-async.py"))["CASES"]
server = runpy.run_path(str(ROOT / "scripts/serve-web.py"))["server"]


def run(*argv, work, success=True):
    env = os.environ.copy()
    env.pop("CANDLE_LIB", None)
    # The SDK's frontend, backend, linker and optimizer must work in isolation.
    if "--target" in argv:
        env.update(PATH="", CANDLE_EMCC=str(work / "no-emcc"), EMSDK="", CANDLE_PYTHON="")
        env.pop("CANDLE_ROOT", None)
    p = subprocess.run(argv, cwd=work, capture_output=True, timeout=150, env=env,
                       encoding="utf-8", errors="replace")
    if (p.returncode == 0) != success:
        raise AssertionError((argv, p.returncode, p.stdout, p.stderr[:2200]))
    return p.stdout if success else p.stderr


@contextmanager
def serving(root, isolated):
    with server(root, isolated=isolated, quiet=True) as httpd:
        thread = Thread(target=httpd.serve_forever, daemon=True)
        thread.start()
        try:
            yield f"http://127.0.0.1:{httpd.server_port}"
        finally:
            httpd.shutdown()
            thread.join()


def run_suite(browser, cc, work, full, fallback, threads):
    def build(name, *flags, src=None, target="web"):
        path = work / (name + ".wasm" if target == "wasm" else name)
        src = src or EXAMPLES / (name + ".candle")
        run(cc, "build", src, "--release", "--target", target, "-o", path, *flags, work=work)
        if target == "web":
            assert (path / "index.html").is_file() and (path / "main.wasm").is_file()
            assert all(f.suffix in (".html", ".js", ".wasm") for f in path.iterdir())
        return path

    @contextmanager
    def check(name, expected="", code=0, count=1, origin=full, init=None):
        page = browser.new_page()
        errors = []
        page.on("pageerror", lambda e: errors.append(str(e)))
        try:
            if init:
                page.add_init_script(init)
            page.goto(f"{origin}/{name}/")
            page.wait_for_function("window.Candle && Candle.exitCode !== null", timeout=15000)
            actual = page.evaluate("[Candle.exitCode, Candle.threads, document.querySelector('#candle-output').textContent]")
            assert actual == [code, count, expected], (name, actual, errors)
            yield page
            assert not errors, (name, errors)
            print(f"PASS {name}, {count} thread(s), isolated={origin == full}", flush=True)
        finally:
            page.close()

    # Boot a relocated SDK, away from the source tree and build tools.
    sdk = work / "SDK"
    isolated_cc = sdk / "bin" / ("candlec" + EXE)
    isolated_cc.parent.mkdir(parents=True)
    shutil.copy2(cc, isolated_cc)
    shutil.copytree(ROOT / "lib", sdk / "lib", ignore=shutil.ignore_patterns("tests", "examples", "*.exe"))
    entry = work / "demo.candle"
    shutil.copyfile(EXAMPLES / "showcase.candle", entry)
    run(isolated_cc, "build", entry, "--target", "web", "--release", "-o", work / "standalone_sdk", work=work)
    with check("standalone_sdk", count=4) as page:
        assert page.locator("#equation").inner_text() == "T (2, 3)"

    # A no-main library must be callable with no system imports.
    pure = build("math", "--export", "add,mix", target="wasm")
    assert pure.stat().st_size < 1024, "arithmetic exports included runtime state"
    console = build("guest", src=ROOT / "examples/async_await.candle", target="wasm")
    native = work / ("host" + EXE)
    run(cc, "build", EXAMPLES / "host.candle", "--release", "-o", native, work=work)
    assert run(native, pure, work=work).strip() == "42"
    assert run(native, console, "run", work=work).strip() == ASYNC["async_await"][1].strip()
    print("PASS Candle -> Wasm -> Candle, with and without WASI", flush=True)
    for name, case, expected in [
        ("system_sandbox", "system/tests/sandbox.candle", "System sandbox checks passed"),
        ("process_sandbox", "process/tests/snapshot.candle", "process sandbox passed"),
        ("process_monitor", "process/tests/monitor.candle", "process monitor sandbox passed"),
    ]:
        build(name, src=ROOT / "lib" / case)
        with check(name, expected + "\n"):
            pass
        standalone = build(name, src=ROOT / "lib" / case, target="wasm")
        assert run(native, standalone, "run", work=work).strip() == expected
        print(f"PASS standalone {name}")
    for name, src, expected in [
        ("json", ROOT / "runtime/web/tests/json.candle", "json-ok"),
        ("handles", ROOT / "examples/parallel_handles.candle", "42\n49\n7"),
    ]:
        standalone = build(name, src=src, target="wasm")
        assert run(native, standalone, "run", work=work).strip() == expected
        print(f"PASS standalone {name}")
    build("handles_web", src=ROOT / "examples/parallel_handles.candle")
    with check("handles_web", "42\n49\n7\n", count=4):
        pass

    exported = work / "export.candle"
    exported.write_text("int add(int a, int b) => a + b;\nint main() { return 0; }\n", encoding="utf-8")
    build("bridge", "--export", "add", src=exported)
    with check("bridge") as page:
        assert page.evaluate("""async () => {
            await Candle.ready;
            const {module, instance} = await WebAssembly.instantiateStreaming(fetch('/math.wasm'), {});
            instance.exports._initialize();
            return [WebAssembly.Module.imports(module).length,
                String(instance.exports.add(9007199254740992n, 1n)),
                instance.exports.mix(4, 20, .25), String(Candle.exports.add(19n, 23n)), await Candle.done];
        }""") == [0, "9007199254740993", 8, "42", 0]

    build("library", "--export", "add,mix", src=EXAMPLES / "math.candle")
    with check("library") as page:
        assert page.evaluate("String(Candle.exports.add(21n,21n))") == "42"

    # Run host calls on a real promise queue, including errors and removal.
    imports = work / "invoke.candle"
    imports.write_text("""
import web;

Future<int> main() async {
    String text = await Web.invoke("echo", "你好" + chr(0) + "🚀");
    if (text != "JS 你好" + chr(0) + "🚀") { return 1; }
    int errors = 0;
    try { String a = await Web.invoke("removed", ""); }
    catch (StateError e) { if (e.message.contains("removed")) { errors++; } }
    try { String b = await Web.invoke("fails", ""); }
    catch (StateError e) { if (e.message == "rejected") { errors++; } }
    if (errors != 2) { return 2; }
    print("invoke-ok");
    return 0;
}
""", encoding="utf-8")
    build("invoke", "--threads", "3", src=imports)
    init = """window.addEventListener('candle:init', () => {
        Candle.register('echo', async text => 'JS ' + text);
        Candle.register('fails', async () => { throw new Error('rejected'); });
        const remove = Candle.register('removed', s => s);
        remove();
    });"""
    for origin, n in [(full, 3), (fallback, 1)]:
        with check("invoke", "invoke-ok\n", count=n, origin=origin, init=init):
            pass

    # Copies must survive growth, embedded NUL, and an input aliasing its result.
    for origin, n in [(full, 4), (fallback, 1)]:
        if n == 4:
            build("strings", "--threads", "4", "--export", "joinText,echoText")
        with check("strings", count=n, origin=origin) as page:
            assert page.evaluate(r"""() => {
                const {joinText, echoText} = Candle.exports;
                const text = 'A\u0000你好🚀';
                let bad = false;
                try { joinText(text, 1); } catch (ex) { bad = ex instanceof TypeError; }
                if (!bad || joinText(text, 'B') !== text + 'B') return false;
                for(let i=0;i<6000;i++) if(echoText(text)!==text) return false;
                return echoText('') === '';
            }""")

    build("dom")
    with check("dom") as page:
        page.locator("#counter").click()
        assert page.locator("#counter").inner_text() == "Clicks 1"
        assert page.evaluate("localStorage.getItem('candle.clicks')") == "1"
        page.wait_for_function("document.querySelector('#timer').textContent === 'ready'")
        assert page.evaluate("Array.from(document.querySelector('#sample').getContext('2d').getImageData(4,4,1,1).data)") == [34, 170, 102, 255]
    build("dom_fetch")
    with check("dom_fetch") as page:
        assert page.locator("#fetch-status").inner_text() == "200"
        assert "text/html" in page.locator("#fetch-status").get_attribute("data-type")
    build("dom_json")
    with check("dom_json") as page:
        assert page.locator("#json-result").inner_text() == "9007199254740993"
    build("dom_checks", "--threads", "3")
    with check("dom_checks", "dom-checks-ok\n", count=3):
        pass
    build("runtime")
    with check("runtime", "runtime-ok\n"):
        pass
    build("packed", "--threads", "2", src=ROOT / "lib/typed_data/tests/buffer_conformance.candle")
    for origin, n in [(full, 2), (fallback, 1)]:
        with check("packed", "typed-data-ok\n", count=n, origin=origin):
            pass

    # A simple calculation must not start a pool just because a different
    # tensor method knows how to dispatch a matrix partition.
    vectors = build("tensor_vectors", src=ROOT / "lib/panum/tests/packed_vectors.candle")
    assert not (vectors / "main.mt.wasm").exists()
    with check("tensor_vectors", "Packed vector checks passed\n"):
        pass
    for name, src, expected in [
        ("tensor_tiles", "panum/tests/packed_kernel", "Packed tensor kernel checks passed"),
        ("dense_tiles", "panum/tests/dense_tiles", "Dense tile checks passed"),
        ("checksums", "zlib/tests/checksum_views", "Checksum views passed"),
        ("task_slices", "concurrent/tests/task_slices", "TaskPool slice checks passed"),
    ]:
        build(name, "--threads", str(threads), src=ROOT / "lib" / (src + ".candle"))
        for origin, n in [(full, threads), (fallback, 1)]:
            with check(name, expected+"\n", count=n, origin=origin) as page:
                if name in ("tensor_tiles", "dense_tiles") and n > 1:
                    assert page.evaluate("Module._candle_web_worker_jobs()") > 0

    build("parallel", "--threads", str(threads))
    build("parallel_recovery")
    for origin, n in [(full, threads), (fallback, 1)]:
        with check("parallel", f"parallel-ok\n{n}\n2147450880\n", count=n, origin=origin) as page:
            if n > 1:
                workers, jobs = page.evaluate("[Module._candle_web_worker_count(), Module._candle_web_worker_jobs()]")
                assert 0 < workers <= n - 1 and jobs >= workers, (workers, jobs)
                print(f"Observed {workers} workers and {jobs} worker jobs")
        with check("parallel_recovery", "parallel-recovery-ok\n", count=4 if n > 1 else 1, origin=origin):
            pass

    build("showcase")
    for origin, n in [(full, 4), (fallback, 1)]:
        with check("showcase", count=n, origin=origin) as page:
            assert page.locator("#equation").inner_text() == "T (2, 3)"
            page.locator("#knot-5").click()
            assert page.locator("#equation").inner_text() == "T (4, 5)"
            page.reload()
            page.wait_for_function("Candle.exitCode === 0")
            assert page.locator("#knot-5").get_attribute("aria-pressed") == "true"
            page.set_viewport_size({"width": 390, "height": 844})
            assert page.evaluate("document.documentElement.scrollWidth <= innerWidth")
    for name, (status, output) in ASYNC.items():
        build(name, src=ROOT / "examples" / (name + ".candle"))
        with check(name, output, status):
            pass

    for flags, message in [
        (["--target", "web", "--threads", "0"], "1 through 32"),
        (["--target", "wasm", "--threads", "2"], "requires --target web"),
        (["--target", "wasm", "--export", "unknown"], "unknown Candle function"),
        (["--target", "wasm", "--export", "add,add"], "duplicate export"),
        (["--target", "wasm", "--mcp"], "requires --target native"),
    ]:
        err = run(cc, "build", exported, *flags, work=work, success=False)
        assert message in err, (flags, err)
    print("PASS five rejected flag combinations")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--compiler", type=Path, default=ROOT / "bin" / ("candlec" + EXE))
    parser.add_argument("--channel", default="chrome", help="chrome, msedge, or chromium for Playwright's browser")
    parser.add_argument("--threads", type=int, default=4, choices=range(2, 33))
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="Candle Web ") as name, sync_playwright() as pw:
        work = Path(name)
        channel = None if args.channel == "chromium" else args.channel
        browser = pw.chromium.launch(channel=channel, headless=True)
        try:
            with serving(work, True) as full, serving(work, False) as fallback:
                run_suite(browser, args.compiler.resolve(), work, full, fallback, args.threads)
        finally:
            browser.close()


if __name__ == "__main__":
    main()
