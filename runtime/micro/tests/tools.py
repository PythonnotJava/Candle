"""End-to-end diagnostics for a running device_tools, strip or flow example."""

import argparse
import json
import subprocess
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
p = argparse.ArgumentParser()
p.add_argument("--http", type=int, default=8073)
p.add_argument("--stress", type=int, default=0)
a = p.parse_args()
proc = subprocess.Popen(
    [ROOT / "bin/candlem.exe", "mcp", "--http", str(a.http)],
    stdin=subprocess.PIPE,
    stdout=subprocess.PIPE,
    text=True,
    encoding="utf-8",
)
seq = 0
meta = {
    "io.modelcontextprotocol/protocolVersion": "2026-07-28",
    "io.modelcontextprotocol/clientCapabilities": {},
}


def request(method, **params):
    global seq
    seq += 1
    payload = dict(
        jsonrpc="2.0", method=method, id=seq, params=dict(_meta=meta, **params)
    )
    proc.stdin.write(json.dumps(payload) + "\n")
    proc.stdin.flush()
    response = json.loads(proc.stdout.readline())
    assert response["id"] == seq, response
    return response


def call(name, bad=False, **args):
    response = request("tools/call", name=name, arguments=args)
    r = response["result"]
    assert r["isError"] == bad, response
    return r["content"][0]["text"] if bad else r.get("structuredContent")


try:
    print(request("server/discover")["result"]["supportedVersions"])
    tools = {x["name"]: x for x in request("tools/list")["result"]["tools"]}
    print("tools", list(tools))
    assert (
        "Zero-based"
        in tools["fibonacci"]["inputSchema"]["properties"]["n"]["description"]
    )
    assert request("tools/call", name="hidden")["error"]["code"] == -32602
    assert "integer" in call("fibonacci", bad=True, n=True)
    first = call("metrics") if "metrics" in tools else call("status")
    print(first, flush=True)
    assert call("fibonacci", n=20) == 6765
    assert call("echo", text="你好！") == "Candle Micro / 你好！"
    assert call("echo", text="λ\n\0", prefix=False) == "λ\n\0"
    assert call("scale", values=[2, 3, -4.5], factor=0.5) == [1, 1.5, -2.25]
    assert call("scale", values=[]) == []
    assert "0 to 90" in call("fibonacci", bad=True, n=-1)
    assert call("fibonacci", n=10) == 55
    for i in range(a.stress):
        assert call("echo", text="x" * 160) == ("Candle Micro / " + "x" * 160)
    time.sleep(0.35)
    last = call("metrics") if "metrics" in tools else call("status")
    print(last)
    if "metrics" in tools and first["running"]:
        assert last["frames"] > first["frames"] and last["errors"] == 0
    print(seq, "requests passed")
finally:
    proc.stdin.close()
    proc.wait(timeout=5)
