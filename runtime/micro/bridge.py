"""Candle MCP host. Only a validated function index and typed bytes reach the device."""

import binascii
import http.client
import json
import math
import secrets
import struct
import sys
import threading
from pathlib import Path

VERSION = "2026-07-28"
PROTOCOL = "io.modelcontextprotocol/protocolVersion"
CAPABILITIES = "io.modelcontextprotocol/clientCapabilities"
META = {PROTOCOL: VERSION, CAPABILITIES: {}}


def pack(schema, value, path):
    t = schema["type"]
    if t == "object" and type(value) is dict:
        order = schema["required"]
        if set(value) != set(order):
            raise ValueError(f"{path}: expected {order}")
        return b"".join(
            pack(schema["properties"][k], value[k], path + "." + k) for k in order
        )
    if t == "array" and type(value) is list and len(value) <= 32:
        return bytes([len(value)]) + b"".join(
            pack(schema["items"], v, path + f"[{i}]") for i, v in enumerate(value)
        )
    if t == "integer" and type(value) is int and -(1 << 63) <= value < 1 << 63:
        return struct.pack("<q", value)
    if t == "number" and type(value) in (int, float) and math.isfinite(value):
        return struct.pack("<d", value)
    if t == "boolean" and type(value) is bool:
        return bytes([value])
    if t == "string" and type(value) is str:
        data = value.encode()
        if len(data) <= 382:
            return struct.pack("<H", len(data)) + data
    raise ValueError(f"{path}: invalid or oversized {t}")


def unpack(schema, buf):
    pos = 0

    def take(n):
        nonlocal pos
        if n > len(buf) - pos:
            raise ValueError("truncated result")
        pos += n
        return buf[pos - n : pos]

    def read(s):
        t = s["type"]
        if t == "object":
            return {k: read(s["properties"][k]) for k in s["required"]}
        if t == "array":
            size = take(1)[0]
            if size > 32:
                raise ValueError("array exceeds device limit")
            return [read(s["items"]) for _ in range(size)]
        if t == "integer":
            return struct.unpack("<q", take(8))[0]
        if t == "number":
            value = struct.unpack("<d", take(8))[0]
            if not math.isfinite(value):
                raise ValueError("non-finite result")
            return value
        if t == "boolean":
            v = take(1)[0]
            if v > 1:
                raise ValueError("invalid bool")
            return bool(v)
        if t == "string":
            return take(int.from_bytes(take(2), "little")).decode("utf-8")
        raise ValueError("unsupported output type")

    result = read(schema) if schema else None
    if pos != len(buf):
        raise ValueError("unexpected bytes after result")
    return result


def frame(body):
    return (
        b"~"
        + (body + struct.pack("<H", binascii.crc_hqx(body, 0xFFFF))).hex().encode()
        + b"\n"
    )


def probe(catalog):
    """Check firmware identity and the dispatch loop without invoking user tools."""
    if not catalog:
        return b"", b""
    nonce = secrets.token_bytes(4)
    return frame(nonce + struct.pack("<QH", catalog["tag"], 65535)), frame(
        nonce + b"\x03"
    ).strip()


class Wire:
    def __init__(self, send, log):
        self.send = send
        self.log = log
        self.lock = threading.Lock()
        self.pending = None

    def receive(self, line):
        if not line.startswith("~"):
            return False
        try:
            raw = bytes.fromhex(line[1:])
        except ValueError:
            return False
        if not 7 <= len(raw) <= 400 or binascii.crc_hqx(
            raw[:-2], 0xFFFF
        ) != int.from_bytes(raw[-2:], "little"):
            return False
        with self.lock:
            if self.pending and raw[:4] == self.pending[0]:
                self.pending[2].append(raw[4:-2])
                self.pending[1].set()
        return True

    def call(self, tag, info, args):
        tool = info["tool"]
        if not isinstance(args, dict):
            raise ValueError("arguments must be an object")
        args = {**info["defaults"], **args}
        names = info["order"]
        if set(args) != set(names):
            raise ValueError("expected arguments: " + ", ".join(names))
        properties = tool["inputSchema"]["properties"]
        payload = b"".join(pack(properties[k], args[k], k) for k in names)
        if len(payload) > 384:
            raise ValueError("arguments exceed 384 wire bytes")
        nonce = secrets.token_bytes(4)
        body = nonce + struct.pack("<QH", tag, info["index"]) + payload
        ready = threading.Event()
        results = []
        with self.lock:
            if self.pending:
                raise ValueError("device busy")
            self.pending = (nonce, ready, results)
        try:
            self.log("mcp", "→ " + tool["name"])
            self.send(frame(body))
            if not ready.wait((info["timeout"] or 30000) / 1000):
                raise ValueError(
                    "device deadline exceeded; the function may still be running"
                )
        finally:
            with self.lock:
                self.pending = None
        status = results[0][0]
        if status == 4:
            raise ValueError(unpack({"type": "string"}, results[0][1:]))
        if status:
            raise ValueError(
                {
                    1: "firmware and catalog differ",
                    2: "invalid arguments",
                    3: "unknown tool index",
                    5: "unhandled Candle exception",
                    6: "oversized result",
                }.get(status, "device error")
            )
        value = unpack(tool.get("outputSchema"), results[0][1:])
        self.log("mcp", "← " + tool["name"] + " · OK")
        return value


def error(id, code, message):
    return dict(jsonrpc="2.0", id=id, error=dict(code=code, message=message))


def request(msg, catalog, invoke, headers=None):
    if (
        type(msg) is not dict
        or msg.get("jsonrpc") != "2.0"
        or type(msg.get("method")) is not str
        or "result" in msg
        or "error" in msg
    ):
        return 400, error(None, -32600, "Invalid Request")
    if "id" not in msg:
        return 202, None
    id = msg["id"]
    if type(id) not in (str, int):
        return 400, error(None, -32600, "Invalid id")
    method = msg["method"]
    params = msg.get("params", {})
    if type(params) is not dict:
        return 400, error(id, -32602, "Expected parameters")
    if method not in ("server/discover", "tools/list", "tools/call"):
        return 404, error(id, -32601, "Method not found")
    meta = params.get("_meta")
    if (
        type(meta) is not dict
        or not isinstance(meta.get(PROTOCOL), str)
        or type(meta.get(CAPABILITIES)) is not dict
    ):
        return 400, error(
            id, -32602, "Missing MCP protocolVersion or clientCapabilities"
        )
    if meta[PROTOCOL] != VERSION:
        e = error(id, -32022, "Unsupported protocol version")
        e["error"]["data"] = dict(supported=[VERSION], requested=meta[PROTOCOL])
        return 400, e
    if headers is not None:
        expected = {
            "Mcp-Method": method,
            "Mcp-Protocol-Version": VERSION,
            "Mcp-Name": params.get("name") if method == "tools/call" else None,
        }
        for k, v in expected.items():
            if headers.get(k) != v:
                return 400, error(id, -32020, "Missing or mismatched " + k)
    tools = catalog.get("tools", {})
    if method == "server/discover":
        result = dict(
            supportedVersions=[VERSION],
            capabilities={"tools": {}},
            ttlMs=1000,
            cacheScope="private",
        )
    elif method == "tools/list":
        if "cursor" in params:
            return 400, error(id, -32602, "Unknown cursor")
        result = dict(
            tools=[row["tool"] for row in tools.values()],
            ttlMs=1000,
            cacheScope="private",
        )
    else:
        name = params.get("name")
        if type(name) is not str or name not in tools:
            return 400, error(id, -32602, "Unknown tool")
        if type(params.get("arguments", {})) is not dict:
            return 400, error(id, -32602, "Invalid arguments")
        info = tools[name]
        try:
            value = invoke(catalog["tag"], info, params.get("arguments", {}))
            result = dict(isError=False, content=[])
            if "outputSchema" in info["tool"]:
                text = (
                    value
                    if isinstance(value, str)
                    else json.dumps(value, ensure_ascii=False)
                )
                result.update(
                    structuredContent=value, content=[dict(type="text", text=text)]
                )
        except (ValueError, OverflowError, RuntimeError, OSError) as ex:
            result = dict(isError=True, content=[dict(type="text", text=str(ex))])
    result.update(
        resultType="complete",
        _meta={
            "io.modelcontextprotocol/serverInfo": dict(
                name=catalog.get("name", "candle-micro"), version="0.1.0"
            )
        },
    )
    return 200, dict(jsonrpc="2.0", id=id, result=result)


def endpoint(port):
    return Path(__file__).parent / ".local" / f"bridge-{port}.json"


def stdio(args):
    """Forward MCP JSON lines to the local UART owner. No logs on stdout."""
    for line in sys.stdin.buffer:
        msg = None
        try:
            if len(line) > 131072:
                raise ValueError("message too large")
            msg = json.loads(line)
            info = json.loads(endpoint(args.http).read_text("utf-8"))
            if args.port and info["port"] != args.port:
                raise RuntimeError("serial port mismatch")
            if args.board and info["board"] != args.board:
                raise RuntimeError("board mismatch")
            c = http.client.HTTPConnection("127.0.0.1", args.http, timeout=86405)
            try:
                c.request(
                    "POST",
                    "/rpc",
                    line,
                    {"Content-Type": "application/json", "X-Micro-Key": info["token"]},
                )
                res = c.getresponse()
                data = res.read()
                if res.status == 202:
                    continue
                if res.status == 403:
                    raise RuntimeError("bridge authentication failed")
                reply = json.loads(data)
            finally:
                c.close()
        except ValueError:
            reply = error(None, -32700, "Parse error")
        except (OSError, RuntimeError, http.client.HTTPException, KeyError) as e:
            reply = error(
                msg.get("id") if isinstance(msg, dict) else None,
                -32603,
                "Start candlem web first: " + str(e),
            )
        print(json.dumps(reply, ensure_ascii=True, separators=(",", ":")), flush=True)
