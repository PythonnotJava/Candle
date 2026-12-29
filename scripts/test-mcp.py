"""End-to-end MCP 2026-07-28 protocol checks against compiled Candle programs."""
import argparse
from contextlib import contextmanager
from http.client import HTTPConnection
import json
import os
from pathlib import Path
from queue import Queue
import re
import subprocess
import threading
import time

ROOT = Path(__file__).resolve().parents[1]
EXT = ".exe" if os.name == "nt" else ""
VERSION = "2026-07-28"
META = {"io.modelcontextprotocol/protocolVersion": VERSION,
        "io.modelcontextprotocol/clientCapabilities": {}}


def request(method, id=1, **params):
    return {"jsonrpc": "2.0", "id": id, "method": method, "params": {"_meta": dict(META), **params}}


def call(tool, **args):
    return request("tools/call", name=tool, arguments=args)


def read_lines(pipe):
    lines = Queue()
    def read():
        for line in pipe:
            lines.put(line)
        lines.put(None)
    threading.Thread(target=read, daemon=True).start()
    return lines


@contextmanager
def server(cmd, env, http=False):
    flags = ["--transport", "http", "--port", "0"] if http else ["--transport", "stdio"]
    proc = subprocess.Popen([*cmd, *flags], cwd=ROOT, env=env, stdin=subprocess.PIPE,
                            stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, encoding="utf8")
    out, err = read_lines(proc.stdout), read_lines(proc.stderr)
    try:
        if http:
            line = err.get(timeout=10)
            assert line and "http://127.0.0.1:" in line, line
            yield int(re.search(r":(\d+)/mcp", line)[1])
        else:
            def send(msg):
                print(json.dumps(msg), file=proc.stdin, flush=True)
            def receive():
                line = out.get(timeout=35)
                assert line, list(err.queue)
                return json.loads(line)
            yield send, receive
    finally:
        proc.stdin.close()
        if http:
            proc.terminate()
        try:
            proc.wait(5)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait()
        proc.stdout.close()
        proc.stderr.close()


def rpc(send, receive, msg):
    send(msg)
    value = receive()
    assert value["id"] == msg["id"], value
    return value


def invoke(send, receive, name, **args):
    result = rpc(send, receive, call(name, **args))["result"]
    assert not result["isError"], result
    return result.get("structuredContent")


def readings():
    msg = call("filter_readings", input={"label": "烛光\"\\\n", "values": [-2, 0, 3.5]})
    msg["params"]["_meta"]["progressToken"] = "read1"
    return msg


def events(msgs):
    assert [m["method"] for m in msgs[:-1]] == ["notifications/progress"] * 2, msgs
    assert [m["params"]["progress"] for m in msgs[:-1]] == [0, 1]
    assert all(m["params"]["progressToken"] == "read1" for m in msgs[:-1])
    assert msgs[-1]["result"]["structuredContent"] == {"label": "烛光\"\\\n", "values": [0.0, 3.5]}


def check_stdio(cmd, env):
    with server(cmd, env) as (send, receive):
        info = rpc(send, receive, request("server/discover"))["result"]
        assert info["supportedVersions"] == [VERSION] and "tools" in info["capabilities"]
        tools = rpc(send, receive, request("tools/list"))["result"]["tools"]
        assert [t["name"] for t in tools] == ["add", "filter_readings"]
        assert tools[0]["inputSchema"]["properties"]["a"]["description"] == "第一个整数"
        assert tools[0]["outputSchema"]["type"] == "integer"
        assert tools[1]["inputSchema"]["properties"]["minimum"]["default"] == 0
        assert invoke(send, receive, "add", a=20, b=22) == 42
        for bad in ({"a": 1}, {"a": 1, "b": True}, {"a": 1, "b": 2, "c": 3}):
            assert rpc(send, receive, call("add", **bad))["result"]["isError"]
        assert rpc(send, receive, call("main"))["error"]["code"] == -32602
        assert rpc(send, receive, request("initialize"))["error"]["code"] == -32601
        assert rpc(send, receive, request("tools/list", _meta={}))["error"]["code"] == -32602
        old = request("tools/list", _meta={**META, "io.modelcontextprotocol/protocolVersion":"2025-11-25"})
        assert rpc(send, receive, old)["error"]["code"] == -32022
        send(readings())
        events([receive(), receive(), receive()])


def check_http(cmd, env):
    with server(cmd, dict(env, CANDLE_MCP_TOKEN="test-local"), http=True) as port:
        def post(msg, status=200, method="POST", path="/mcp", **extra):
            conn = HTTPConnection("127.0.0.1", port, timeout=12)
            headers = {"Content-Type": "application/json", "Accept": "application/json, text/event-stream",
                       "Authorization": "Bearer test-local", "MCP-Protocol-Version": VERSION,
                       "Mcp-Method": msg["method"]}
            if "name" in msg["params"]:
                headers["Mcp-Name"] = msg["params"]["name"]
            conn.request(method, path, json.dumps(msg), {**headers, **extra})
            response = conn.getresponse()
            body = response.read().decode()
            conn.close()
            assert response.status == status, (status, response.status, body)
            assert not response.getheader("Mcp-Session-Id")
            if response.getheader("Content-Type") == "text/event-stream":
                return [json.loads(x[5:]) for x in body.splitlines() if x.startswith("data:")]
            return json.loads(body) if body else None

        add = call("add", a=2, b=3)
        assert post(add)["result"]["structuredContent"] == 5
        events(post(readings()))
        post(add, 403, Origin="https://invalid.example")
        post(add, 401, Authorization="Bearer wrong")
        post(add, 405, method="GET")
        post(add, 405, method="DELETE")
        post(add, 404, path="/sse")
        post(request("initialize"), 404)
        for k in ("Mcp-Name", "Mcp-Method", "MCP-Protocol-Version"):
            assert post(add, 400, **{k:"wrong"})["error"]["code"] == -32020
        assert post(add, **{"Mcp-Name":"=?base64?YWRk?="})["result"]["structuredContent"] == 5


def check_model(cmd, env):
    with server(cmd, env) as (send, receive):
        tools = rpc(send, receive, request("tools/list"))["result"]["tools"]
        names = {t["name"]: t for t in tools}
        assert names["estimate_cost"]["description"] == "根据开机台数和单台转速计算总成本。"
        assert names["solve_plant"]["inputSchema"]["required"] == ["model"]
        assert invoke(send, receive, "estimate_cost", machines=4, speed=3.75) == 120.25
        key = invoke(send, receive, "create_plant", demand=15)
        other = invoke(send, receive, "create_plant", demand=15)
        assert isinstance(key, str) and key != other
        assert invoke(send, receive, "solve_plant", model=key)["machines"] == 4
        invoke(send, receive, "set_machines", model=key, count=3)
        changed = invoke(send, receive, "solve_plant", model=key, threads=2)
        assert changed["machines"] == 3 and abs(changed["cost"] - 123) < 0.0001
        assert invoke(send, receive, "solve_plant", model=other)["machines"] == 4
        invoke(send, receive, "close_plant", model=key)
        assert rpc(send, receive, call("solve_plant", model=key))["result"]["isError"]


def check_worker(cmd, env):
    with server(cmd, env) as (send, receive):
        key = invoke(send, receive, "openBox", ttl=5000)
        assert rpc(send, receive, call("fail"))["result"]["content"][0]["text"] == "expected"
        assert "timed out" in rpc(send, receive, call("busy"))["result"]["content"][0]["text"]
        assert invoke(send, receive, "readBox", box=key) == 42
        slow = call("busy")
        slow["params"]["_meta"]["progressToken"] = 1
        send(slow)
        assert receive()["method"] == "notifications/progress"
        send({"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":1}})
        send(request("tools/list", id=2))
        assert receive()["id"] == 2
        expired = invoke(send, receive, "openBox", ttl=80)
        time.sleep(0.15)
        assert rpc(send, receive, call("readBox", box=expired))["result"]["isError"]
        assert invoke(send, receive, "readBox", box=key) == 42


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--debug", action="store_true")
    parser.add_argument("--offline", action="store_true")
    parser.add_argument("--with-scip", action="store_true")
    parser.add_argument("--bin-dir", type=Path, default=ROOT / "build" / "mcp-tests")
    opts = parser.parse_args()
    profile = "debug" if opts.debug else "release"
    compiler = ROOT / "target" / profile / ("candlec" + EXT)
    out = opts.bin_dir.resolve()
    out.mkdir(exist_ok=True, parents=True)
    env = dict(os.environ, CANDLE_GC_STRESS="1", CANDLE_ROOT=str(ROOT), CANDLE_LIB=str(ROOT / "pkgs"))
    env.pop("CANDLE_MCP_TOKEN", None)
    if opts.offline:
        env["CARGO_NET_OFFLINE"] = "true"

    def build(src, name):
        binary = out / (name + EXT)
        result = subprocess.run([compiler,"build",src,"--"+profile,"--mcp","-o",binary],
                                cwd=ROOT, env=env, capture_output=True, timeout=180)
        assert not result.returncode, result.stderr.decode(errors="replace")[-2000:]
        return {"native":[binary], "interpreter":[compiler,"run",src,"--mcp","--backend","interpreter"]}

    example = ROOT / "examples/mcp_tools.candle"
    for backend, cmd in build(example, "mcp-tools").items():
        check_stdio(cmd, env)
        check_http(cmd, env)
        bad = subprocess.run([*cmd,"--transport","sse"], cwd=ROOT, env=env, capture_output=True, timeout=12)
        assert bad.returncode != 0 and b"stdio and http" in bad.stderr
        print("PASS MCP discovery, calls, validation, HTTP and progress", backend)

    src = out / "worker.candle"
    src.write_text('''import mcp;
class Box { int n = 42; }
/// Create an expiring box.
@register()
Handle<Box> openBox(int ttl) => Handle<Box>(Box(), ttl: ttl);
/// Read a box.
@register()
int readBox(Handle<Box> box) => box.value.n;
/// Simulate a long-running tool.
@register(timeout: 350)
void busy() {
    Mcp.progress(0.0, 1.0);
    when (true) {}
}
/// Ensure prints cannot corrupt protocol output.
@register()
void fail() { print("log"); throw "expected"; }
''', encoding="utf8")
    for backend, cmd in build(src, "mcp-worker").items():
        check_worker(cmd, env)
        print("PASS MCP timeouts, cancellation, handles and errors", backend)
    if opts.with_scip:
        for backend, cmd in build(ROOT / "spec/examples/mcp/server.candle","mcp-plant").items():
            check_model(cmd, env)
            print("PASS MCP Sciple and wrapper", backend)

    invalid = out / "invalid.candle"
    for program, error in [
        ("@register() int f() => 1;", "description"),
        ("/// hi\n@register(timeout: 0) int f() => 1;", "invalid option"),
        ('/// hi\n@register(name:"a") int f() => 1;\n/// hi\n@register(name:"a") int g() => 2;', "duplicate tool"),
        ("class A { @register() int f() => 1; }", "top-level"),
        ("/// hi\nint f(int a) => a;\n@registerWrapper() int g(int a) => f(a+1);", "directly forward"),
        ("int main() => 0;", "no @register"),
    ]:
        invalid.write_text(program, encoding="utf8")
        result = subprocess.run([compiler,"check",invalid,"--mcp"], cwd=ROOT, env=env, capture_output=True, timeout=10)
        assert result.returncode and error in result.stderr.decode(), (program,result.stderr)
    print("PASS MCP compiler diagnostics")


if __name__ == "__main__":
    main()
