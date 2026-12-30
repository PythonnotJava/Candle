"""Compile Candle Web I/O examples and exercise them in a real isolated browser."""

import argparse
import base64
from contextlib import contextmanager
import hashlib
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
import os
from pathlib import Path
import subprocess
import tempfile
from threading import Event, Thread
from urllib.parse import urlsplit

from playwright.sync_api import sync_playwright


ROOT = Path(__file__).resolve().parents[1]
CC = ROOT / "bin" / ("candlec.exe" if os.name == "nt" else "candlec")
SAMPLE = bytes([0, 128, 255])

# The server holds the second write until the consumer issues a separate request.
# A client that buffers the whole response cannot satisfy this handshake.
IO_SOURCE = r'''
import web;
import typed_data;

void ensure(bool ok, String label) {
    if (!ok) { throw StateError("I/O test failed for " + label); }
}

// Browser chunk boundaries need not coincide with the server's writes.
Future<int> prefix(WebStreamResponse response) async {
    int total = 0;
    int n = 0;
    when (n < 3) {
        Uint8List? data = await response.read(timeoutMs:3000);
        if (data == null) { throw StateError("Missing first block"); }
        n += data!.length;
        total += data!.sum();
    }
    return total;
}

Future<int> main() async {
    String path = "candle-web-io-persistence.bin";
    if (Web.queryParameter("resume") != null) {
        Uint8List persisted = await WebFiles.read(path);
        bool removed = await WebFiles.remove(path);
        ensure(removed && persisted.length == 3 && persisted.sum() == 383, "OPFS across pages");
        print("dom-persistence-ok");
        return 0;
    }
    ensure(Web.queryParameter("hello") == "你好" && Web.queryParameter("missing") == null, "URL parameters");
    ensure(Web.url().contains(Web.origin()), "URL origin");
    Uint8List raw = Uint8List.fromList([13, 0, 128, 255, 14]);
    Uint8List body = Uint8List.sublistView(raw, start:1, end:4);
    WebResponse reply = await Fetch.postBytes("/binary", body);
    ensure(reply.status == 201 && reply.bytes().sum() == 383, "binary upload");
    WebStreamResponse echo = await Fetch.open("/binary", method:"POST", body:body, contentType:"application/octet-stream");
    int result = await prefix(echo);
    ensure(echo.status == 201 && result == 383, "stream after upload");
    echo.cancel();

    WebStreamResponse first = await Fetch.open("/parts");
    int firstTotal = await prefix(first);
    ensure(firstTotal == 382, "initial chunk");
    Future<Uint8List?> pending = first.read();
    bool rejected = false;
    try { Uint8List? duplicate = await first.read(); }
    catch (StateError error) { rejected = error.message.contains("pending"); }
    ensure(rejected, "concurrent pull");
    first.cancel();
    Uint8List? stopped = await pending;
    ensure(stopped == null, "cancel pending read");

    WebStreamResponse early = await Fetch.open("/parts");
    await for (Uint8List part in early.chunks(timeoutMs:3000)) {
        ensure(part.isNotEmpty, "before early break");
        break;
    }
    Uint8List? afterBreak = await early.read(timeoutMs:500);
    ensure(afterBreak == null, "break cancels the pending body");

    WebStreamResponse slow = await Fetch.open("/parts");
    int slowTotal = await prefix(slow);
    ensure(slowTotal == 382, "initial block before timeout");
    bool expired = false;
    try { Uint8List? late = await slow.read(timeoutMs:30); }
    catch (StateError error) { expired = error.message.contains("timeout"); }
    ensure(expired, "read timeout");

    int parts = 0;
    int total = 0;
    WebStreamResponse last = await Fetch.open("/parts");
    await for (Uint8List part in last.chunks(timeoutMs:3000)) {
        parts++;
        total += part.sum();
        if (total == 382) {
            WebResponse release = await Fetch.get("/release");
            ensure(release.ok, "release second write");
        }
    }
    ensure(parts >= 2 && total == 559, "whole streaming response");
    bool written = await WebFiles.write(path, body);
    ensure(written, "OPFS commit");
    print("dom-io-ok");
    return 0;
}
'''


class Handler(SimpleHTTPRequestHandler):
    """Static page server and tiny, loopback-only fixtures for the exact test messages."""

    protocol_version = "HTTP/1.1"

    def __init__(self, request, address, server):
        super().__init__(request, address, server, directory=str(server.web_root))

    def log_message(self, *args):
        pass

    def end_headers(self):
        self.send_header("Cross-Origin-Opener-Policy", "same-origin")
        self.send_header("Cross-Origin-Embedder-Policy", "require-corp")
        self.send_header("Cache-Control", "no-store")
        super().end_headers()

    def do_POST(self):
        if self.path != "/binary" or self.headers.get("Content-Type") != "application/octet-stream":
            return self.send_error(400)
        if self.headers.get("Content-Length") != str(len(SAMPLE)) or self.rfile.read(len(SAMPLE)) != SAMPLE:
            return self.send_error(422)
        self.send_response(201)
        self.send_header("Content-Type", "application/octet-stream")
        self.send_header("Content-Length", str(len(SAMPLE)))
        self.end_headers()
        self.wfile.write(SAMPLE)

    def do_GET(self):
        path = urlsplit(self.path).path
        if path == "/echo":
            return self.websocket_echo()
        if path == "/release":
            self.server.release.set()
            self.send_response(204)
            self.end_headers()
            return
        if path != "/parts":
            return super().do_GET()
        self.send_response(200)
        self.send_header("Content-Type", "application/octet-stream")
        self.send_header("Content-Length", "5")
        self.send_header("Connection", "close")
        self.end_headers()
        self.wfile.write(bytes([0, 127, 255]))
        self.wfile.flush()
        if self.server.release.wait(timeout=10):
            try:
                self.wfile.write(b"XY")
            except OSError:
                pass  # A timed out or explicitly cancelled client has gone away.

    def websocket_echo(self):
        # This test-only peer accepts one short text frame, one short binary
        # frame and a close handshake. No general-purpose WebSocket dependency.
        key = self.headers.get("Sec-WebSocket-Key")
        if (self.headers.get("Origin") != self.server.origin or not key
                or self.headers.get("Upgrade", "").lower() != "websocket"):
            return self.send_error(400)
        accept = hashlib.sha1((key + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11").encode("ascii")).digest()
        self.send_response(101)
        self.send_header("Upgrade", "websocket")
        self.send_header("Connection", "Upgrade")
        self.send_header("Sec-WebSocket-Accept", base64.b64encode(accept).decode("ascii"))
        self.end_headers()
        self.close_connection = True
        self.connection.settimeout(5)
        for opcode, expected in ((1, "Candle\0🪔".encode()), (2, SAMPLE), (8, b"\x03\xe8done")):
            frame = self.rfile.read(2)
            if frame != bytes([128 | opcode, 128 | len(expected)]):
                return
            mask = self.rfile.read(4)
            data = self.rfile.read(len(expected))
            if len(mask) != 4 or bytes(b ^ mask[i % 4] for i, b in enumerate(data)) != expected:
                return
            self.wfile.write(bytes([128 | opcode, len(expected)]) + expected)
            self.wfile.flush()


@contextmanager
def serving(root):
    with ThreadingHTTPServer(("127.0.0.1", 0), Handler) as httpd:
        httpd.web_root = root
        httpd.origin = f"http://127.0.0.1:{httpd.server_port}"
        httpd.release = Event()
        thread = Thread(target=httpd.serve_forever, daemon=True)
        thread.start()
        try:
            yield httpd.origin
        finally:
            httpd.release.set()
            httpd.shutdown()
            thread.join()


def check(browser, origin, demo, threads):
    page = browser.new_page()
    errors = []
    page.on("pageerror", lambda error: errors.append(str(error)))
    page.set_default_timeout(15000)
    try:
        page.goto(f"{origin}/{demo}/?hello=%E4%BD%A0%E5%A5%BD")
        if demo == "dom_upload":
            assert page.locator("#send").is_disabled()
            page.locator("#upload").set_input_files({
                "name": "candle.bin", "mimeType": "application/octet-stream", "buffer": SAMPLE
            })
            assert page.locator("output").inner_text() == "candle.bin"
            page.locator("#send").click()
            page.wait_for_function("document.querySelector('output').innerText === 'Sent 3 bytes'")
        page.wait_for_function("window.Candle && Candle.exitCode !== null")
        actual = page.evaluate("[Candle.exitCode, Candle.threads, document.querySelector('#candle-output').textContent]")
        expected = [0, threads, demo.replace("_", "-") + "-ok\n"]
        assert actual == expected, (demo, actual, errors)
        if demo == "dom_io":
            page.goto(f"{origin}/{demo}/?resume=1")
            page.wait_for_function("window.Candle && Candle.exitCode !== null")
            assert page.evaluate("Candle.exitCode") == 0
            assert page.locator("#candle-output").text_content() == "dom-persistence-ok\n"
        if demo == "dom_files":
            with page.expect_download() as download:
                page.locator("#download").click()
            assert download.value.suggested_filename == "candle.bin"
            assert download.value.path().read_bytes() == SAMPLE
        assert not errors, (demo, errors)
        print(f"PASS {demo}, {threads} thread(s)", flush=True)
    except Exception:
        print(demo, errors, page.locator("body").inner_text()[:800], flush=True)
        raise
    finally:
        page.close()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--compiler", type=Path, default=CC)
    parser.add_argument("--channel", default="chrome", help="chrome, msedge or chromium")
    parser.add_argument("--threads", type=int, default=1, choices=range(1, 33))
    args = parser.parse_args()
    compiler = args.compiler.resolve()
    demos = ["dom_bytes", "dom_io", "dom_socket", "dom_files", "dom_upload"]
    with tempfile.TemporaryDirectory(prefix="Candle Web IO ") as temp, sync_playwright() as pw:
        workspace = Path(temp)
        site = workspace / "site"
        site.mkdir()
        fixture = workspace / "dom_io.candle"
        fixture.write_text(IO_SOURCE, encoding="utf-8")
        for demo in demos:
            source = fixture if demo == "dom_io" else ROOT / "examples" / "web" / (demo + ".candle")
            subprocess.run([compiler, "build", source, "--release", "--target", "web",
                            "--threads", str(args.threads), "-o", site / demo],
                           cwd=workspace, timeout=180, check=True)
        channel = None if args.channel == "chromium" else args.channel
        browser = pw.chromium.launch(channel=channel, headless=True)
        try:
            with serving(site) as origin:
                for demo in demos:
                    check(browser, origin, demo, args.threads)
        finally:
            browser.close()


if __name__ == "__main__":
    main()
