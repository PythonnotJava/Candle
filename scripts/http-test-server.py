"""Local fixtures for the interpreter and native HTTP tests."""
import json
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer


class Handler(BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path == "/slow":
            time.sleep(3)
            return
        if self.path == "/headers":
            names = ("Authorization", "X-Candle")
            body = json.dumps({"headers": {k: self.headers.get(k) for k in names}}).encode()
            mime = "application/json"
        elif self.path == "/hello":
            body = b"Candle"
            mime = "text/plain"
        else:
            self.send_error(404)
            return
        self.send_response(200)
        self.send_header("Content-Type", mime)
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Connection", "close")
        self.end_headers()
        self.wfile.write(body)


if __name__ == "__main__":
    with ThreadingHTTPServer(("127.0.0.1", 18081), Handler) as server:
        server.serve_forever()
