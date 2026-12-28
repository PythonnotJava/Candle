"""Loopback checks for Candle's TCP, UDP and WebSocket libraries."""

import argparse
import os
from pathlib import Path
import subprocess
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]
EXT = ".exe" if os.name == "nt" else ""


def require(result, expected):
    if result.returncode or result.stdout.strip() != expected:
        raise RuntimeError(f"{result.args}: {result.returncode}\n"
                           f"{result.stdout}\n{result.stderr}")


def check_pair(server, client, env):
    with tempfile.TemporaryDirectory() as tmp:
        ready = Path(tmp) / "port"
        server_env = dict(env, CANDLE_WS_ROLE="server", CANDLE_WS_PORT="0",
                          CANDLE_WS_READY=str(ready))
        with subprocess.Popen(server, cwd=ROOT, env=server_env, text=True,
                              stdout=subprocess.PIPE, stderr=subprocess.PIPE) as proc:
            try:
                # A TCP readiness probe would consume the only accept.
                deadline = time.monotonic() + 15
                while proc.poll() is None and time.monotonic() < deadline:
                    try:
                        port = ready.read_text(encoding="ascii").strip()
                    except (FileNotFoundError, PermissionError):
                        port = ""
                    if port.isdigit() and int(port) > 0:
                        break
                    time.sleep(0.02)
                else:
                    if proc.poll() is not None:
                        out, err = proc.communicate()
                        raise RuntimeError(f"Server failed to start\n{out}\n{err}")
                    raise TimeoutError("Server did not publish its port")
                client_env = dict(env, CANDLE_WS_ROLE="client", CANDLE_WS_PORT=port)
                result = subprocess.run(client, cwd=ROOT, env=client_env, timeout=20,
                                        text=True, capture_output=True)
                require(result, "websocket-client-ok")
                out, err = proc.communicate(timeout=15)
                require(subprocess.CompletedProcess(server, proc.returncode, out, err),
                        "websocket-server-ok")
            finally:
                if proc.poll() is None:
                    proc.kill()
                    proc.communicate()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin-dir", type=Path, help="reuse already compiled demo binaries")
    parser.add_argument("--debug", action="store_true")
    parser.add_argument("--offline", action="store_true")
    options = parser.parse_args()
    profile = "debug" if options.debug else "release"
    compiler = ROOT / "target" / profile / ("candlec" + EXT)
    env = dict(os.environ, CANDLE_ROOT=str(ROOT), CANDLE_LIB=str(ROOT / "pkgs"))
    if options.offline:
        env["CARGO_NET_OFFLINE"] = "true"
    out = options.bin_dir.resolve() if options.bin_dir else ROOT / "build" / "network"
    if not options.bin_dir:
        out.mkdir(parents=True, exist_ok=True)
        flags = [] if options.debug else ["--release"]
        subprocess.run(["cargo", "build", "--locked", *flags, "-p", "candle-cli",
                        "-p", "candle-runtime"], cwd=ROOT, env=env, check=True)
        for name in ("socket_demo", "websocket_demo"):
            subprocess.run([compiler, "build", ROOT / "examples" / (name + ".candle"),
                            "--" + profile, "-o", out / (name + EXT)],
                           cwd=ROOT, env=env, check=True)

    def command(backend, name):
        if backend == "native":
            return [out / (name + EXT)]
        return [compiler, "run", ROOT / "examples" / (name + ".candle"),
                "--backend", "interpreter"]

    backends = ("interpreter", "native")
    env["CANDLE_GC_STRESS"] = "1"
    for backend in backends:
        require(subprocess.run(command(backend, "socket_demo"), cwd=ROOT, env=env,
                               text=True, capture_output=True, timeout=20), "socket-ok")
        print(f"PASS TCP and UDP {backend}")
    for server in backends:
        for client in backends:
            check_pair(command(server, "websocket_demo"), command(client, "websocket_demo"), env)
            print(f"PASS WebSocket server={server} client={client}")


if __name__ == "__main__":
    main()
