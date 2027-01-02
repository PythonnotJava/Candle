from playwright.sync_api import sync_playwright
from pathlib import Path
import os

ROOT = Path(__file__).resolve().parents[2]
with sync_playwright() as p:
    b = p.chromium.launch(headless=True, executable_path=p.chromium.executable_path)
    page = b.new_page(viewport={"width": 1440, "height": 887})
    page.set_default_timeout(8000)
    unexpected = []
    page.on("pageerror", lambda e: unexpected.append(str(e)))
    page.on(
        "console",
        lambda m: print("console", m.text[:145]) if m.type == "error" else None,
    )
    url = os.getenv("TEST_URL", "http://127.0.0.1:8087/site/")
    # Reject actual external traffic. A hosting provider may insert a script
    # whose request is blocked by the workbench CSP before it reaches the network.
    external = set()
    page.on(
        "request",
        lambda r: (
            external.add(r) if r.method != "GET" or not r.url.startswith(url) else None
        ),
    )

    def failed(r):
        if (
            r in external
            and r.failure == "csp"
            and r.method == "GET"
            and r.resource_type == "script"
        ):
            print("External script blocked by CSP", r.url)
            external.remove(r)
        else:
            unexpected.append((r.url, r.failure))

    page.on("requestfailed", failed)
    loading = []
    page.route("**/examples.json", lambda route: loading.append(route))
    page.goto(url)
    for _ in range(100):
        if loading:
            break
        page.wait_for_timeout(30)
    assert loading and page.is_disabled("#run") and page.is_disabled("#flash")
    page.keyboard.press("Control+Enter")
    assert not page.locator("#log").inner_text().strip()
    loading[0].continue_()
    page.wait_for_function('()=>document.querySelector("#status").textContent==="就绪"')

    def run(key, expected):
        page.click("#clear")
        page.click('[data-sample="' + key + '"]')
        page.click("#run")
        page.wait_for_function(
            'v=>document.getElementById("log").innerText.includes(v)||document.querySelector(".bad")!==null',
            arg=expected,
        )
        log = page.inner_text("#log")
        print(key, log[-184:].replace("\n", " "), flush=True)
        assert expected in log and not page.query_selector(".bad")

    def tool(key, params=None):
        page.select_option("#tool", key)
        if params is not None:
            page.fill("#params", params)
        n = page.locator("#log .good").count()
        page.click("#invoke")
        page.wait_for_function(
            'n=>document.querySelectorAll("#log .good").length>n||document.querySelector(".bad")!==null',
            arg=n,
        )
        print(page.inner_text("#log")[-110:], flush=True)
        assert not page.query_selector(".bad")

    try:
        run("hello", "5050")
        tool("sum", '{"n":23}')
        assert "276" in page.inner_text("#log")
        page.screenshot(path=str(ROOT / ".local/ide.png"))
        run("flow", "R run")
        page.wait_for_selector("#pixels span")
        tool("metrics")
        page.screenshot(path=str(ROOT / ".local/flow-ide.png"))
        page.click("#pause")
        page.wait_for_function(
            '()=>document.querySelector("#simstate").innerText==="已暂停"'
        )
        page.click("#step")
        page.click("#pause")
        tool("freeze")
        tool("flow", '{"period":34}')
        run("device_tools", "device tools")
        tool("echo", '{"text":"中文回环"}')
        tool("scale", '{"values":[2,-3],"factor":2.5}')
        run("console", "serial console")
        page.fill("#input", "p")
        page.press("#input", "Enter")
        page.wait_for_function(
            '()=>document.querySelector("#log").innerText.includes("pong")'
        )
        run("async", "timers-ok")
        page.select_option("#board", "stm32f103c8")
        run("device_tools", "device tools")
        tool("fibonacci", '{"n":20}')
        page.select_option("#board", "stm32f103c6")
        run("async", "timers-ok")
        page.click("#clear")
        page.fill("#code", "int main(){ print(43 * 321); return 0; }")
        page.click("#run")
        page.wait_for_function(
            '()=>document.querySelector("#log").innerText.includes("13803")'
        )
        page.click("#clear")
        page.fill("#code", "int main(){ int z = ; return 0; }")
        page.click("#build")
        page.wait_for_selector("#log .bad")
        print(page.inner_text("#log")[-168:])
        page.once("dialog", lambda dialog: dialog.accept())
        page.click("#restore")
        assert "int z = ;" not in page.input_value("#code")
        page.click("#clear")
        page.click("#skillTab")
        page.fill(
            "#code",
            '---\nname: demo\ndescription: test\nmetadata: {format: "1", package: demo, sdk: ">=9.0.0"}\n---',
        )
        page.click("#build")
        page.wait_for_selector("#log .bad")
        assert "9.0.0" in page.inner_text("#log")
        project = ROOT / ".local" / "pages-import"
        lib = project / "pkgs" / "helpers" / "lib"
        lib.mkdir(parents=True, exist_ok=True)

        def manifest(name, extra=""):
            return (
                f'---\nname: {name}\ndescription: Imported demo\nmetadata:\n  format: "1"\n  package: {name}\n  sdk: ">=0.1.3"\n  version: "1.2.3"\n'
                + extra
                + "---\n"
            )

        (project / "main.candle").write_text(
            "import helpers; int main(){print(square(123));return 0;}"
        )
        (project / "SKILL.md").write_text(
            manifest("example", '  dependencies: {helpers: "^1.0.0"}\n')
        )
        (lib / "helpers.candle").write_text("int square(int n)=>n*n;")
        (lib.parent / "SKILL.md").write_text(manifest("helpers"))
        page.click("#clear")
        page.set_input_files("#directory", str(project))
        page.wait_for_function(
            '()=>document.querySelector("#code").value.includes("square(123)")'
        )
        page.click("#run")
        page.wait_for_function(
            '()=>document.querySelector("#log").innerText.includes("15129")'
        )
        with page.expect_download() as download:
            page.click("#binary")
        assert download.value.path().read_bytes()[0:4] == bytes.fromhex("00280020")
        page.click("#skillTab")
        page.fill("#code", manifest("example", '  dependencies: {helpers: "^2.0.0"}\n'))
        page.click("#build")
        page.wait_for_selector("#log .bad")
        assert "helpers 1.2.3" in page.inner_text("#log")
        page.set_viewport_size({"width": 390, "height": 810})
        page.wait_for_timeout(200)
        assert page.evaluate("document.body.scrollWidth") == 390
        assert not external, [r.url for r in external]
        assert not unexpected, unexpected
        print("UI checks passed")
    finally:
        page.screenshot(path=str(ROOT / ".local/last-ide.png"))
        b.close()
