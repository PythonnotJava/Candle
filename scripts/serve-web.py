"""Serve a local Candle Web build with shared-memory support."""
from argparse import ArgumentParser
from functools import partial
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import re


class WebHandler(SimpleHTTPRequestHandler):
    extensions_map = {**SimpleHTTPRequestHandler.extensions_map, ".wasm": "application/wasm"}

    def end_headers(self):
        if self.server.isolated:
            self.send_header("Cross-Origin-Opener-Policy", "same-origin")
            self.send_header("Cross-Origin-Embedder-Policy", "require-corp")
        self.send_header("Cache-Control", "no-store")
        super().end_headers()

    def send_head(self):
        target = Path(self.translate_path(self.path)).resolve()
        if target.is_dir():
            target = (target / "index.html").resolve()
        if not target.is_relative_to(Path(self.directory)) or not target.is_file():
            self.send_error(404)
            return None
        self.remaining = None
        if target.suffix.lower() in {".mp4", ".webm", ".mov", ".mp3", ".wav", ".ogg"}:
            # HTMLMediaElement seeks by byte range, even for a local preview.
            request = self.headers.get("Range", "")
            match = re.fullmatch(r"bytes=([0-9]{0,20})-([0-9]{0,20})", request)
            if match and any(match.groups()) and not self.headers.get("If-Range"):
                return self.send_range(target, *match.groups())
        return super().send_head()

    def send_range(self, target, first, last):
        """Stream one byte interval without buffering a complete media file."""
        size = target.stat().st_size
        start = int(first) if first else max(0, size - int(last))
        end = min(size - 1, int(last)) if first and last else size - 1
        if start > end:
            self.send_response(416)
            self.send_header("Content-Range", f"bytes */{size}")
            self.send_header("Content-Length", "0")
            self.end_headers()
            return None
        stream = target.open("rb")
        try:
            stream.seek(start)
            self.remaining = end - start + 1
            self.send_response(206)
            self.send_header("Content-Type", self.guess_type(str(target)))
            self.send_header("Accept-Ranges", "bytes")
            self.send_header("Content-Length", str(self.remaining))
            self.send_header("Content-Range", f"bytes {start}-{end}/{size}")
            self.end_headers()
            return stream
        except Exception:
            stream.close()
            raise

    def copyfile(self, source, outputfile):
        # Cancelling a compute job can interrupt its Worker script or Wasm download.
        try:
            if self.remaining is None:
                super().copyfile(source, outputfile)
                return
            while self.remaining:
                chunk = source.read(min(self.remaining, 64 * 1024))
                if not chunk:
                    break
                outputfile.write(chunk)
                self.remaining -= len(chunk)
        except (BrokenPipeError, ConnectionAbortedError, ConnectionResetError):
            pass

    def log_message(self, *args):
        if not self.server.quiet:
            super().log_message(*args)


def server(root, port=0, isolated=True, quiet=False):
    handler = partial(WebHandler, directory=str(Path(root).resolve()))
    httpd = ThreadingHTTPServer(("127.0.0.1", port), handler)
    httpd.isolated = isolated
    httpd.quiet = quiet
    return httpd


if __name__ == "__main__":
    parser = ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path, nargs="?", default=Path("release/web"))
    parser.add_argument("--port", type=int, default=8080)
    parser.add_argument("--no-isolation", action="store_true", help="test single-thread fallback")
    args = parser.parse_args()
    if not (args.directory / "index.html").is_file():
        parser.error("expected a Candle Web directory containing index.html")
    with server(args.directory, args.port, not args.no_isolation) as httpd:
        print(f"Serving {args.directory} at http://127.0.0.1:{httpd.server_port}/", flush=True)
        try:
            httpd.serve_forever()
        except KeyboardInterrupt:
            pass
