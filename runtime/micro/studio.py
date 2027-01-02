"""Bounded, single-device serial bridge. The browser never supplies a shell or filesystem path."""

from driver import *
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from collections import deque
from urllib.parse import urlsplit
import secrets, threading, serial, codecs, ipaddress
import bridge


def start(args):
    addr = ipaddress.ip_address(args.bind)
    if addr.version != 4 or addr.is_unspecified:
        raise ValueError("use a specific local IPv4 address")
    local = addr.is_loopback
    if args.command == "mcp" and not local:
        raise ValueError("MCP is restricted to loopback")
    mcp_token = os.getenv("CANDLEM_MCP_TOKEN", "")
    if mcp_token and (len(mcp_token) < 24 or not mcp_token.isascii()):
        raise ValueError("CANDLEM_MCP_TOKEN must have at least 24 ASCII characters")
    target = profile(args.board)
    if not args.port:
        raise ValueError("specify a serial port with -p")
    if not local and not os.getenv("CANDLEM_WEB_TOKEN"):
        raise ValueError("set CANDLEM_WEB_TOKEN for LAN terminal access")
    token = secrets.token_urlsafe(32) if local else os.environ["CANDLEM_WEB_TOKEN"]
    if len(token) < 24:
        raise ValueError("use a random token of at least 24 characters")
    examples = {
        p.name: p.read_text("utf-8-sig")
        for p in sorted((ROOT / "examples").glob("*.candle"))
    }
    for name in ("device_tools", "flow", "strip"):
        examples[name + ".candle"] = (
            ROOT / "examples" / name / "main.candle"
        ).read_text("utf-8-sig")

    def catalog():
        path = device_path(target["id"], args.port)
        return (json.loads(path.read_text("utf-8")) if path.exists() else {}) or {}

    default = catalog().get("name", "console") + ".candle"
    current = (
        Path(args.source).read_text("utf-8-sig")
        if args.source
        else examples.get(default, examples["console.candle"])
    )
    web = ROOT / "web"
    scratch = BUILD / "studio"
    scratch.mkdir(exist_ok=True, parents=True)
    events = deque(maxlen=1400)
    guard = threading.RLock()
    serial_lock = threading.RLock()
    busy = threading.Lock()
    device = None
    seq = 0

    def event(kind, s):
        nonlocal seq
        with guard:
            seq += 1
            events.append([seq, kind, str(s)[:4096], time.time()])

    def connect():
        nonlocal device
        with serial_lock:
            if device:
                return
            s = serial.Serial(
                port=None, baudrate=args.baud, timeout=0.01, write_timeout=1
            )
            s.port = args.port
            s.dtr = False
            s.rts = False
            s.open()
            device = s
            event("status", "已连接 " + args.port)

    def disconnect():
        nonlocal device
        with serial_lock:
            if device:
                device.close()
            device = None

    def send_packet(data):
        with serial_lock:
            if not device:
                raise ValueError("board disconnected")
            if device.write(data) != len(data):
                raise ValueError("short serial write")

    wire = bridge.Wire(send_packet, event)

    def invoke(tag, info, values):
        if not busy.acquire(False):
            raise ValueError("bridge busy")
        try:
            return wire.call(tag, info, values)
        finally:
            busy.release()

    def receive():
        nonlocal device
        decoder = codecs.getincrementaldecoder("utf-8")("replace")
        buf = ""
        while True:
            time.sleep(0.003 if wire.pending else 0.009)
            try:
                with serial_lock:
                    if not device:
                        continue
                    raw = device.read(min(device.in_waiting or 1, 4096))
                if raw:
                    buf += decoder.decode(raw).replace("\r", "")
                    while "\n" in buf:
                        line, buf = buf.split("\n", 1)
                        if line and not wire.receive(line):
                            event("rx", line)
                if buf and ((not raw and not buf.startswith("~")) or len(buf) > 2048):
                    event("rx", buf)
                    buf = ""
            except (OSError, serial.SerialException) as e:
                event("error", e)
                disconnect()

    def launch(action, code, example):
        nonlocal current
        try:
            current = code
            # Build a private project copy. Never overwrite the user's example.
            folder = scratch / "single"
            if example in ("flow.candle", "strip.candle", "device_tools.candle"):
                folder = scratch / Path(example).stem
                for pkg in ("device_tools", folder.name):
                    shutil.copytree(
                        ROOT / "examples" / pkg, scratch / pkg, dirs_exist_ok=True
                    )
            folder.mkdir(exist_ok=True)
            filename = folder / "main.candle"
            filename.write_text(code, encoding="utf-8")
            event("status", "开始编译 · " + target["id"])
            cmd = [BIN, "build", str(filename), "-b", target["id"]]
            if action == "simulate":
                cmd[1] = "simulate"

            def execute(argv):
                proc = sp.Popen(
                    argv,
                    stdout=sp.PIPE,
                    stderr=sp.STDOUT,
                    env={**os.environ, "PYTHONUNBUFFERED": "1", "RUST_BACKTRACE": "0"},
                )
                for b in proc.stdout:
                    line = b.decode("utf8", "replace").strip()
                    if line:
                        event("build", line)
                if proc.wait():
                    raise RuntimeError("任务失败，请检查编译或设备日志")

            execute(cmd)
            if action == "run":
                event("status", "释放串口，正在写入应用分区")
                built = json.loads((BUILD / target["id"] / "app.json").read_text())
                if Path(built["source"]) != filename or filename.read_text(
                    "utf-8"
                ) != code.replace("\r\n", "\n"):
                    raise ValueError("build changed. Please retry.")
                disconnect()
                try:
                    execute(
                        [
                            BIN,
                            "flash",
                            "-b",
                            target["id"],
                            "-p",
                            args.port,
                            "--expect-image",
                            built["image"],
                        ]
                    )
                finally:
                    time.sleep(0.24)
                    connect()
                with serial_lock:
                    device.dtr = False
                    device.rts = True
                    time.sleep(0.12)
                    device.rts = False
                event("status", "固件已写入，重新监测串口")
            else:
                event("status", "任务完成")
        except Exception as e:
            event("error", e)
        finally:
            busy.release()

    class Handler(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def give(self, data, status=200, mime="application/json"):
            blob = (
                data
                if isinstance(data, bytes)
                else json.dumps(data, ensure_ascii=False).encode()
            )
            self.send_response(status)
            for k, v in [
                ("Content-Type", mime + "; charset=utf-8"),
                ("Cache-Control", "no-store"),
                ("Content-Length", str(len(blob))),
                ("X-Content-Type-Options", "nosniff"),
                (
                    "Content-Security-Policy",
                    "default-src 'self'; style-src 'self'; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'",
                ),
                ("Referrer-Policy", "no-referrer"),
            ]:
                self.send_header(k, v)
            self.end_headers()
            try:
                self.wfile.write(blob)
            except OSError:
                pass

        def allowed(self):
            return (
                self.headers.get("Host") == authority
                and self.headers.get("Origin", origin) == origin
            )

        def do_GET(self):
            if not self.allowed():
                return self.give({}, 403)
            req = urlsplit(self.path).path
            content = {
                "/": ("index.html", "text/html"),
                "/main.js": ("main.js", "text/javascript"),
                "/style.css": ("style.css", "text/css"),
            }
            if req not in content:
                return self.give({}, 404)
            f, mime = content[req]
            data = (web / f).read_bytes()
            if local and req == "/":
                data = data.replace(b"__TOKEN__", token.encode())
            self.give(data, mime=mime)

        def do_POST(self):
            op = self.path.lstrip("/")
            external = op == "mcp" and local
            if not self.allowed():
                return self.give({}, 403)
            if external:
                if not mcp_token or not secrets.compare_digest(
                    self.headers.get("Authorization", "").encode(),
                    ("Bearer " + mcp_token).encode(),
                ):
                    return self.give({}, 401)
                if self.headers.get_content_type() != "application/json":
                    return self.give({}, 415)
            elif not secrets.compare_digest(
                self.headers.get("X-Micro-Key", "").encode(), token.encode()
            ):
                return self.give({"error": "认证失败"}, 403)
            try:
                n = int(self.headers.get("Content-Length", "0"))
                if not 0 < n <= 131072:
                    raise ValueError("request too large")
                try:
                    data = json.loads(self.rfile.read(n))
                except (ValueError, RecursionError):
                    if op in ("rpc", "mcp"):
                        return self.give(bridge.error(None, -32700, "Parse error"), 400)
                    raise ValueError("invalid request")
                if op in ("rpc", "mcp"):
                    if not local:
                        return self.give({}, 403)
                    status, result = bridge.request(
                        data, catalog(), invoke, self.headers if external else None
                    )
                    return self.give(result if result is not None else b"", status)
                if type(data) is not dict:
                    raise ValueError("expected object")
                if op == "init":
                    return self.give(
                        dict(
                            board=target["id"],
                            arch=target["arch"],
                            os=target["os"],
                            port=args.port,
                            baud=args.baud,
                            source=current if local else "",
                            examples=examples if local else {},
                            canBuild=local and target["platform"] != "host",
                            canFlash=local and target["platform"] == "esp-idf",
                            canSim=local and bool(target.get("emulator")),
                        )
                    )
                if op == "events":
                    after = int(data.get("after", 0))
                    with guard:
                        items = [e for e in events if e[0] > after][:150]
                    return self.give(
                        dict(
                            events=items,
                            connected=device is not None,
                            busy=busy.locked(),
                            tag=catalog().get("tag") if local else None,
                        )
                    )
                if op in ("build", "run", "simulate"):
                    if (
                        not local
                        or target["platform"] == "host"
                        or (op == "run" and target["platform"] != "esp-idf")
                    ):
                        return self.give({}, 403)
                    code = data["source"]
                    if not isinstance(code, str) or not code.strip():
                        raise ValueError("empty source")
                    if not busy.acquire(False):
                        raise ValueError("正在构建")
                    threading.Thread(
                        target=launch, args=(op, code, data.get("example")), daemon=True
                    ).start()
                elif op in ("connect", "disconnect", "reset", "send"):
                    if busy.locked():
                        raise ValueError("任务进行中")
                    if not local and op != "send":
                        return self.give({}, 403)
                    with serial_lock:
                        if op == "connect":
                            connect()
                        elif op == "disconnect":
                            disconnect()
                            event("status", "已断开")
                        elif not device:
                            raise ValueError("串口未连接")
                        elif op == "reset":
                            device.dtr = False
                            device.rts = True
                            time.sleep(0.12)
                            device.rts = False
                            event("status", "硬件复位")
                        else:
                            raw = (
                                bytes.fromhex(data["text"])
                                if data.get("hex")
                                else data["text"].encode()
                            )
                            if not 1 <= len(raw) <= 1024:
                                raise ValueError("send 1–1024 bytes")
                            device.write(raw)
                            event("tx", data["text"].rstrip("\r\n"))
                else:
                    return self.give({}, 404)
                self.give({"ok": True})
            except (
                KeyError,
                TypeError,
                ValueError,
                OSError,
                serial.SerialException,
            ) as e:
                self.give({"error": str(e)}, 400)

    server = ThreadingHTTPServer((str(addr), args.http), Handler)
    authority = f"{addr}:{server.server_port}"
    origin = "http://" + authority
    log(origin + "/")
    config = bridge.endpoint(server.server_port)
    if local:
        config.parent.mkdir(exist_ok=True, parents=True)
        config.write_text(
            json.dumps(dict(token=token, port=args.port, board=args.board)),
            encoding="utf-8",
        )
        if mcp_token:
            log("HTTP MCP: " + origin + "/mcp")
    try:
        connect()
    except (OSError, serial.SerialException) as e:
        event("error", e)
    threading.Thread(target=receive, daemon=True).start()
    try:
        server.serve_forever()
    finally:
        disconnect()
        server.server_close()
        if local:
            config.unlink(missing_ok=True)
