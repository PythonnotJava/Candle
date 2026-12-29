"""Build the static assets for the Candle manual's in-browser editor.

Install the Rust wasm32-unknown-unknown target, then run
python scripts/build-playground.py /path/to/extend/candle/docs/play
The browser consumes the gzip files with DecompressionStream. No server process,
native extensions or third-party Candle packages are included in the assets.
"""

import argparse
import gzip
import json
import os
from pathlib import Path
import re
import subprocess

ROOT = Path(__file__).resolve().parents[1]
TARGET = "wasm32-unknown-unknown"


def build(out: Path):
    env = dict(os.environ, CARGO_PROFILE_RELEASE_OPT_LEVEL="s", CARGO_PROFILE_RELEASE_LTO="thin",
               RUSTFLAGS="-C link-arg=-zstack-size=16777216 -C link-arg=--max-memory=536870912 -C strip=symbols")
    subprocess.run(["cargo", "build", "--locked", "--release", "--target", TARGET,
                    "-p", "candle-cli", "--lib"], env=env, cwd=ROOT, check=True)
    metadata = subprocess.check_output(["cargo", "metadata", "--format-version", "1", "--no-deps"],
                                       cwd=ROOT)
    target = Path(json.loads(metadata)["target_directory"])
    compiler = (target / TARGET / "release/candle_playground.wasm").read_bytes()
    files = {}
    for source in sorted((ROOT / "lib").rglob("*.candle")):
        rel = source.relative_to(ROOT)
        if {"examples", "tests"} & set(rel.parts) or source.name == "stdlib_demo.candle":
            continue
        files["sdk/" + rel.as_posix()] = source.read_text("utf-8")
    sdk = json.dumps(files, ensure_ascii=False).encode()
    # Retain the two JSON bridges needed by the MCP adapters. Never ship
    # device, network or storage bindings to the console worker.
    runtime = (ROOT / "runtime/web/images/main.js").read_text("utf-8")
    runtime = re.sub(r"^function web_(?!json_)\w+\(.*?^\}\n", "", runtime, flags=re.M | re.S)
    runtime = re.sub(r"^[ \t]*/\*\* @export \*/ web_(?!json_).*\n", "", runtime, flags=re.M)
    if set(re.findall(r"@export \*/ (web_\w+):", runtime)) != {"web_json_quote", "web_json_parse"}:
        raise RuntimeError("Unexpected browser binding table")
    out.mkdir(parents=True, exist_ok=True)
    for name, data in [("compiler", compiler), ("sdk", sdk)]:
        (out / (name + ".bin")).write_bytes(gzip.compress(data, compresslevel=9, mtime=0))
    (out / "runtime.js").write_bytes(runtime.encode())
    (out / "LICENSE.txt").write_bytes((ROOT / "LICENSE").read_bytes())
    (out / "NOTICE.txt").write_bytes((ROOT / "runtime/web/NOTICE.txt").read_bytes())


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    build(parser.parse_args().out)
