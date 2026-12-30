"""Compile and drive the real Grandeur browser demos with local Chrome."""
import argparse
import json
import os
import runpy
import struct
import subprocess
import zlib
from pathlib import Path
from tempfile import TemporaryDirectory

from playwright.sync_api import sync_playwright

HERE = Path(__file__).resolve().parent
SDK = HERE.parent
serving = runpy.run_path(str(HERE / "test-web.py"))["serving"]
build = runpy.run_path(str(HERE / "build-grandeur-web.py"))["build"]


def advance(page):
    page.evaluate("()=>new Promise(r=>requestAnimationFrame(()=>requestAnimationFrame(r)))")


def canvas_hash(page, x=0, y=0, width=1060, height=720):
    """Sample the actual painted pixels without persisting private content."""
    return page.evaluate("""([x,y,w,h])=>{
        const data=document.querySelector('#grandeur').getContext('2d').getImageData(x,y,w,h).data;
        let v=0; for(let i=0;i<data.length;i+=28)v=(Math.imul(v,31)+data[i]+data[i+1]*256+data[i+2]*65536)|0;
        return v;
    }""", [x, y, width, height])


def drag(page, x, y, dx, dy):
    page.mouse.move(x, y)
    page.mouse.down()
    advance(page)
    page.mouse.move(x+dx, y+dy, steps=5)
    advance(page)
    page.mouse.up()
    advance(page)


def png(data):
    assert data.startswith(b"\x89PNG\r\n\x1a\n")
    i, chunks = 8, {}
    while i < len(data):
        n, tag = struct.unpack_from(">I4s", data, i)
        buf = data[i+8:i+8+n]
        assert struct.unpack_from(">I", data, i+8+n)[0] == zlib.crc32(tag+buf)
        chunks.setdefault(tag, []).append(buf)
        i += n+12
    assert struct.unpack_from(">II", chunks[b"IHDR"][0]) == (2400, 1500)
    assert len(chunks[b"pHYs"]) == 1
    ppm = round(300/.0254)
    assert struct.unpack(">IIB", chunks[b"pHYs"][0]) == (ppm, ppm, 1)
    assert len(b"".join(chunks[b"IDAT"])) > 5000


def widgets(page):
    """Check real gestures and rendered text, including an uncommitted sort."""
    def click(x, y):
        page.mouse.click(x, y)
        advance(page)

    def label(key):
        return page.evaluate("k=>[...words].find(([t])=>t.includes(k))?.[1]", key)

    def jump(title):
        y = label(title)[1]
        page.mouse.move(670, 459)
        page.mouse.wheel(0, (y - 205)*40/48)
        page.wait_for_function("""k=>Math.abs(words.get(k)[1]-205)<2""", arg=title)
        advance(page)

    click(67,128)
    # Read the actual canvas paths on hover. Compare centers in logical units.
    for x,y,diameter in [(493,233,18),(533,531,16)]:
        page.evaluate("window.circles=[]")
        page.mouse.move(x,y)
        advance(page)
        assert page.evaluate("""([px,py,d])=>{
            const near=circles.filter(([x,y])=>Math.abs(x-px)<2 && Math.abs(y-py)<2);
            const knob=near.find(p=>p[2]===d), halo=near.find(p=>p[2]===d+8);
            return !!(knob && halo && Math.hypot(knob[0]-halo[0],knob[1]-halo[1])<.01);
        }""",[x,y,diameter]), ("halo offset",x,y,page.evaluate("circles.slice(-12)"))
    page.evaluate("window.circles=null")
    before = canvas_hash(page,392,732,238,96)
    click(510,704)
    assert before != canvas_hash(page,392,732,238,96)
    # The fully opaque popup must not extend into the old 8px grey fringe.
    assert page.evaluate("""()=>{
        const ctx=document.querySelector('#grandeur').getContext('2d');
        return ctx.getImageData(388,806,1,1).data[0]>228;
    }""")
    page.keyboard.press("Escape")
    advance(page)
    click(68,242)
    for x,y,expected in [(300,333,"整行  ·  gallery"),(568,299,"整列  ·  时间"),(582,365,"当前值    13:16")]:
        click(x,y)
        assert label(expected), expected
    for cancel in (True,False):
        page.mouse.move(321,802)
        page.mouse.down()
        advance(page)
        page.mouse.move(343,871,steps=6)
        advance(page)
        assert label("01       读取数据")[1] > 865, "row did not lift"
        if cancel:
            page.keyboard.press("Escape")
            advance(page)
        page.mouse.up()
        advance(page)
        if cancel:
            assert label("01       读取数据")[1] < 820 and not label("03       读取数据"), "cancel"
        else:
            assert label("03       读取数据"), "drop"
    click(66,586)
    page.wait_for_function("words.has('13. HTML 扩展')")
    # Route the new tab locally. No requests leave the test browser.
    page.context.route("https://**", lambda route: route.fulfill(status=200,body="link test"))
    jump("4.1 普通链接")
    for name,url in [("OpenAI","https://openai.com/"),("Markdown 官方规范","https://commonmark.org/"),
                     ("https://github.com","https://github.com/")]:
        x,y=label(name)
        with page.context.expect_page(timeout=4500) as tab:
            click(x+5,y-5)
        target=tab.value
        target.wait_for_url(url,timeout=3000)
        assert target.evaluate("window.opener===null")
        target.close()
        page.bring_to_front()
        advance(page)
    for name,heading in [("跳转到数学公式","7. 数学公式"),("跳转到代码块","10. 代码块")]:
        x,y=label(name)
        click(x+5,y-5)
        page.wait_for_function("k=>words.get(k)[1]>150 && words.get(k)[1]<235",arg=heading)
        jump("4.1 普通链接")
    print("PASS normal, reference and bare web links, isolated tabs and two Chinese heading anchors")
    jump("8.4 离子反应")
    assert page.evaluate("""()=>{
        const y=k=>words.get(k)[1];
        return y("Δ")<y("CaO")-6 && y("2+")<y("Zn")-5 && y("−1")<y("mol")-5
            && y("Zn")>y("8.6 电化学反应") && y("mol")>y("8.7 物理单位");
    }"""),"chemical labels, charges and unit exponents"
    print("PASS reaction label and charge and unit baselines")
    for title, expected in [("11.1 流程图","Receive Token"), ("11.2 时序图","Send Token"),
                            ("11.3 甘特图","Markdown Engine Development"), ("11.4 类图","MarkdownParser")]:
        jump(title)
        assert label(expected), expected
        if title.startswith("11.1"):
            click(*page.evaluate("copyControl"))
            page.wait_for_function("window.copiedSource?.includes('Receive Token')")
    jump("13. HTML 扩展")
    assert label("HTML 居中内容")
    heading = "14. 复杂混合内容"
    original = label(heading)[1]
    click(436,282)
    assert label(heading)[1] > original + 100, "expand details"
    click(*label("点击展开更多信息"))
    assert abs(label(heading)[1] - original) < 50, "collapse details"
    print("PASS concentric switch and slider, popup bounds, row/column/cell selection, lift, cancel, drop, four Mermaid layouts, source copy, HTML disclosure")


def exercise(browser, site, folder, threads):
    errors = []

    def visit(route, args=(), ui=True, track=False):
        page = browser.new_page(viewport={"width":1040, "height":910} if track else {"width":1060, "height":720})
        if track:
            page.add_init_script("""const drawText=CanvasRenderingContext2D.prototype.fillText;
                window.words = new Map();
                // Verify the original fenced text without writing the system clipboard.
                Object.defineProperty(navigator,"clipboard",{value:{
                    writeText:async s=>{window.copiedSource=s;}
                }});
                const rounded=CanvasRenderingContext2D.prototype.roundRect;
                CanvasRenderingContext2D.prototype.roundRect=function(x,y,w,h,...args){
                    if(window.circles && w===h) circles.push([x+w/2,y+h/2,w]);
                    return rounded.call(this,x,y,w,h,...args);
                };
                CanvasRenderingContext2D.prototype.fillText=function(t,x,y,...args){
                    words.set(t,[x,y]);
                    if (t==="复制源码" && y>170 && y<320) window.copyControl=[x+10,y-4];
                    return drawText.call(this,t,x,y,...args);
                };""")
        page.set_default_timeout(9000)
        page.on("pageerror", lambda exc: errors.append(str(exc.stack)[:400]))
        page.on("console", lambda m: errors.append(m.text[:400]) if m.type=="error" else None)
        page.add_init_script("addEventListener('candle:init',()=>{Module.candleArgs="+json.dumps(args)+"})")
        if route == "counter/":
            # Check rendered values, independent of GPU versus CPU text antialiasing.
            page.add_init_script("""const drawLabel=CanvasRenderingContext2D.prototype.fillText;
                CanvasRenderingContext2D.prototype.fillText=function(value,...args){
                    if(/^-?[0-9]+$/.test(value))window.counterValue=value;
                    return drawLabel.call(this,value,...args);
                };""")
        page.goto(site+"/"+route)
        page.wait_for_function("window.Candle?.exitCode===0")
        if ui:
            page.wait_for_selector("#grandeur")
            advance(page)
        assert not errors, errors
        return page

    page = visit("")
    assert page.evaluate("Candle.threads") == threads
    res = page.request.get(site+"/assets/test_video.mp4", headers={"Range":"bytes=1-12"})
    assert res.status == 206 and res.body() == (folder/"assets/test_video.mp4").read_bytes()[1:13]
    assert page.request.get(site+"/assets/test_video.mp4", headers={"Range":"bytes=90000-"}).status == 416
    seen = set()
    for i in range(15):
        page.mouse.click(70, 93+38*i)
        advance(page)
        if i == 1:
            page.mouse.click(440,655)
            advance(page)
            original = canvas_hash(page,400,641,400,24)
            page.keyboard.press("Control+a")
            advance(page)
            page.keyboard.insert_text("Candle 数据输入 123")
            advance(page)
            page.mouse.click(580,585)
            advance(page)
            assert original != canvas_hash(page,400,641,400,24), "keyboard input"
        if i == 9:
            page.wait_for_timeout(400)
            assert page.evaluate("""()=>{
                const a=document.querySelector('#grandeur').getContext('2d').getImageData(852,222,150,100).data;
                return new Set(new Uint32Array(a.buffer)).size>20;
            }"""), "No decoded MP4"
        if i == 13:
            page.wait_for_function("performance.getEntriesByType('resource').some(e=>e.name.endsWith('example.md'))")
            page.wait_for_timeout(130)
            old = canvas_hash(page,260,290,570,300)
            page.mouse.move(600,400)
            page.mouse.wheel(0,120)
            advance(page)
            assert old != canvas_hash(page,260,290,570,300), "Markdown scroll"
        if i == 14:
            page.wait_for_selector("iframe")
            assert page.frame_locator("iframe").locator("button").inner_text() == "0"
        seen.add(canvas_hash(page,235,25,490,85))
        assert not errors, errors
    assert len(seen)==15, len(seen)
    page.close()
    print("PASS 15 gallery pages, HTTP ranges, video frame, Markdown scroll, sandboxed iframe")

    page = visit("", track=True)
    widgets(page)
    assert not errors, errors
    page.close()

    page = visit("chart/")
    chart = page.locator("#grandeur-semantics [aria-label*=selected]")
    seen = set()
    for _ in range(114):
        label = chart.get_attribute("aria-label")
        kind = label.split("  ")[0].split()[-1]
        assert kind not in seen, (label, len(seen), page.evaluate("document.activeElement.tagName"),errors)
        seen.add(kind)
        if kind == "surface3d":
            before = canvas_hash(page,350,200,600,300)
            drag(page,520,350,135,46)
            page.mouse.move(5,5)
            advance(page)
            assert before != canvas_hash(page,350,200,600,300), "3D rotation"
        page.keyboard.press("PageDown")
        page.wait_for_function("""old=>{
            const label=document.querySelector('#grandeur-semantics [aria-label*=selected]');
            return label && !label.getAttribute('aria-label').includes(" "+old+"  ");
        }""", arg=kind)
        advance(page)
        assert not errors, errors
    assert "surface3d" in seen
    print("PASS 114 distinct chart kinds and 3D drag")
    page.mouse.move(545,365)
    advance(page)
    before = canvas_hash(page,350,220,520,300)
    page.mouse.wheel(0,-120)
    advance(page)
    zoom = canvas_hash(page,350,220,520,300)
    assert zoom != before, "zoom"
    drag(page,510,355,90,43)
    assert zoom != canvas_hash(page,350,220,520,300), "pan"
    page.mouse.click(992,110)
    advance(page)
    page.mouse.click(878,110)
    advance(page)
    drag(page,336,195,650,380)
    assert "  0 selected" not in chart.get_attribute("aria-label"), "brush"
    page.mouse.click(500,43)
    advance(page)
    page.on("dialog",lambda d:d.accept("candle-plot.png") if d.type=="prompt" else d.dismiss())
    with page.expect_download() as event:
        page.mouse.click(643,476)
    assert event.value.suggested_filename=="candle-plot.png"
    png(event.value.path().read_bytes())
    assert not errors, errors
    page.close()
    print("PASS zoom, pan, brush, PNG download with 2400x1500 pixels and 300 dpi")

    page = visit("llm/")
    labels = page.locator("#grandeur-semantics [role=button]")
    boxes = labels.evaluate_all("xs=>xs.map(x=>x.getBoundingClientRect().toJSON())")
    assert len(boxes)==2 and abs(boxes[1]['width']/boxes[0]['width']-3)<.01, boxes
    original = canvas_hash(page,140,145,750,450)
    page.mouse.click(180,676)
    advance(page)
    assert original != canvas_hash(page,140,145,750,450), "closure and series toggle"
    page.set_viewport_size({"width":850,"height":600})
    advance(page)
    assert page.locator("#grandeur").evaluate("c=>c.width===850 && c.height===600")
    page.close()
    page = visit("counter/")
    assert page.evaluate("counterValue") == "0"
    for x, expected in [(616,"1"), (441,"0"), (441,"-1"), (616,"0")]:
        page.mouse.click(x,360)
        page.wait_for_function("v=>window.counterValue===v",arg=expected)
        advance(page)
    page.close()
    visit("layout/",ui=False).close()
    visit("quickstart/").close()
    assert not errors, errors
    print("PASS expression layout, callbacks, resize, layout assertions and chart quickstart")


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--compiler",type=Path,default=SDK/"bin/candlec.exe")
    parser.add_argument("--threads",type=int,default=1)
    args=parser.parse_args()
    with TemporaryDirectory(prefix="Candle Grandeur ") as tmp:
        work=Path(tmp)
        cc=args.compiler.resolve()
        build(work,cc,args.threads)
        for name,src in [("layout","grandeur/tests/grandeur_llm/layout"),("quickstart","grandeur/examples/chart/quickstart"),
                         ("counter","grandeur/examples/grandeur_llm/counter")]:
            subprocess.run([cc,"build",SDK/("pkgs/"+src+".candle"),"--release","--target","web","-o",work/name],
                           cwd=SDK,check=True,env=dict(os.environ,CANDLE_LIB=str(SDK/"pkgs")))
        assert "function sphere(" not in (work/"chart/candle.packages.js").read_text("utf8")
        assert "function decodeAnimation" not in (work/"llm/candle.packages.js").read_text("utf8")
        with sync_playwright() as pw, serving(work,True) as site:
            browser=pw.chromium.launch(channel="chrome",headless=True)
            try:
                exercise(browser,site,work,args.threads)
            finally:
                browser.close()


if __name__=="__main__":
    main()
