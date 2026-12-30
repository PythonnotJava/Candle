"""Regression checks for project-local native and per-module caches.

Run with python scripts/test-native-cache.py [--compiler <path/to/candlec>].
No SDK files are modified. A fresh, isolated project owns all build products.
"""
import argparse
from concurrent.futures import ThreadPoolExecutor
import os
from pathlib import Path
import re
import subprocess
import tempfile

SDK = Path(__file__).resolve().parents[1]
EXT = ".exe" if os.name == "nt" else ""


def check(compiler, work):
    first, second = work / "p1", work / "p2"
    main = work / "main.candle"
    main.write_text("import middle; int main() {print(number()); return 0;}", encoding="utf8")
    (work / "middle.candle").write_text(
        "import dep; int number() {return leaf();}", encoding="utf8")
    cache = work / "build/release/main"
    obj = cache / ("main.obj" if os.name == "nt" else "main.o")
    env = dict(os.environ, CANDLE_ROOT=str(compiler.parent.parent), CANDLE_TRACE_CACHE="1",
               CANDLE_LIB=os.pathsep.join(map(str, (first, second))))
    for key in ("CANDLE_NO_CACHE", "CANDLE_DUMP_LINKED", "CANDLE_TRACE_PRELUDE", "CANDLE_TRACE_VCALL"):
        env.pop(key, None)

    def build(expected, status, *, source=main, label="out", mode="release", settings=env):
        output = work / (label + EXT)
        cmd = [compiler, "build", source, "--" + mode, "-o", output]
        result = subprocess.run(cmd, cwd=work, env=settings, capture_output=True, timeout=120)
        log = (result.stderr + result.stdout).decode("utf8", "replace")
        if expected is None:
            assert result.returncode and status in log, log
            return log
        assert result.returncode == 0, log
        if status:
            assert f"native cache: {status}" in log, log
        got = subprocess.check_output([output], cwd=work, timeout=15).decode("utf8").strip()
        assert got == str(expected), (got, expected, log)
        return log

    def leaf(path, value):
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(f"int leaf() {{return {value};}}", encoding="utf8")

    dep = second / "dep/lib/dep.candle"
    leaf(dep, 11)
    build(11, "miss")
    stamp = obj.stat().st_mtime_ns
    build(11, "hit", label="another-output")
    assert obj.stat().st_mtime_ns == stamp

    # No time-based freshness shortcut. Change a transitive module without
    # changing its timestamp or length, then exercise partial AST reuse.
    old = dep.stat()
    leaf(dep, 12)
    os.utime(dep, ns=(old.st_atime_ns, old.st_mtime_ns))
    log = build(12, "miss")
    stats = re.search(r"module cache (\d+)/(\d+) reused", log)
    assert stats and 0 < int(stats[1]) < int(stats[2]), log
    build(12, "hit")
    with main.open("a", encoding="utf8") as file:
        file.write("\n// Comment-only edit.\n")
    build(12, "object reused")
    build(12, "hit")
    print("Cold, warm, transitive edit, partial module reuse and unchanged IR passed")

    # The old dependency still exists when a higher-priority one appears.
    leaf(first / "dep/lib/dep.candle", 13)
    build(13, "miss")
    alternate = dict(env, CANDLE_LIB=str(second))
    build(12, "miss", settings=alternate)
    build(13, "miss")
    local = work / "dep.candle"
    leaf(local, 14)
    build(14, "miss")
    local.write_text("int leaf() {return missingCacheSymbol();}", encoding="utf8")
    build(None, "missingCacheSymbol")
    local.unlink()
    build(13, "miss")
    print("New package, CANDLE_LIB, sibling shadowing and diagnostics passed")

    for file in (obj, cache / "main.ll", cache / "main.native.cache"):
        data = bytearray(file.read_bytes())
        data[len(data) // 2] ^= 1
        file.write_bytes(data)
        build(13, "miss")
        build(13, "hit")
    build(13, "disabled", settings=dict(env, CANDLE_NO_CACHE="1"))
    build(13, "miss", mode="debug")
    build(13, "hit", mode="debug")
    print("Corrupt object, IR, manifest, bypass and profile isolation passed")

    # Different files with the same stem share a conventional build path.
    # Each linker must see the object belonging to its invocation.
    other = work / "other/main.candle"
    other.parent.mkdir()
    other.write_text("int main() {print(99); return 0;}", encoding="utf8")
    with ThreadPoolExecutor(max_workers=2) as pool:
        one = pool.submit(build, 13, None, label="one")
        two = pool.submit(build, 99, None, source=other, label="two")
        one.result()
        two.result()
    build(13, None)
    build(13, "hit")
    print("Concurrent same-stem builds passed")

    # A doc-only edit is semantic for an exported MCP tool. Do not launch
    # the generated server. Inspect the emitted module and cache trace.
    tool = work / "tool.candle"
    out = work / ("tool" + EXT)
    for description, status in (("Twice", "miss"), ("Twice", "hit"), ("Double", "miss")):
        tool.write_text(f"""import mcp;
/// {description} the input.
/// @param count Input
/// @return Double
@register(name: "twice")
int twice(int count) => count*2;
""", encoding="utf8")
        cmd = [compiler, "build", tool, "--mcp", "--release", "-o", out]
        result = subprocess.run(cmd, cwd=work, env=env, capture_output=True, timeout=120)
        log = (result.stderr + result.stdout).decode("utf8", "replace")
        assert result.returncode == 0 and f"native cache: {status}" in log, log
        ir = (work / "build/release/tool-mcp/tool.ll").read_bytes()
        assert (description + " the input.").encode() in ir
    print("MCP documentation invalidation passed")

    if os.name == "nt" and os.environ.get("PROCESSOR_ARCHITECTURE", "").lower() == "amd64":
        # Keep the test independent of a developer's third-party packages.
        # Both build profiles must prune unused externals, including calls
        # hidden inside an unused library function. Only run may load DLLs.
        package = first / "optional"
        (package / "lib").mkdir(parents=True)
        (package / "lib/optional.candle").write_text(
            "ellipsis int optional_read(); int readOptional(){return optional_read();}",
            encoding="utf8")
        descriptor = package / "SKILL.md"
        header = """---
name: optional
description: Test package
metadata:
  native:
    windows-x64:
      default: bin/first.lib
      interpreter: bin/optional.dll
---
"""
        descriptor.write_text(header, encoding="utf8")
        entry = work / "optional_test.candle"
        entry.write_text("import optional; int main(){print(77);return 0;}", encoding="utf8")
        for mode in ("debug", "release"):
            build(77, "miss", source=entry, mode=mode)
        cmd = [compiler, "run", entry, "--backend", "interpreter"]
        ok = subprocess.run(cmd, cwd=work, env=env, capture_output=True, timeout=60)
        assert ok.returncode == 0 and ok.stdout.strip() == b"77", (ok.stderr, ok.stdout)
        entry.write_text("import optional; int main(){print(readOptional());return 0;}", encoding="utf8")
        build(None, "first.lib", source=entry)
        descriptor.write_text(header.replace("first.lib", "second.lib"), encoding="utf8")
        log = build(None, "second.lib", source=entry)
        assert "native cache: hit" in log, log
        missing = subprocess.run(cmd, cwd=work, env=env, capture_output=True, timeout=60)
        assert missing.returncode and b"optional.dll" in missing.stderr, missing.stderr
        descriptor.write_text(header.replace("first.lib", "../../bad.lib"), encoding="utf8")
        build(None, "invalid native package path", source=entry)
        descriptor.write_text(header[:-4] + "  native-providers:\n    optional_read: absent\n---\n", encoding="utf8")
        build(None, "requires package absent", source=entry)
        print("Dead package calls, lazy interpreter plug-ins, optional providers and relink validation passed")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--compiler", type=Path, default=SDK / "bin" / ("candlec" + EXT))
    parser.add_argument("--work", type=Path, help="Parent directory for temporary projects")
    args = parser.parse_args()
    if args.work:
        args.work.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=args.work, prefix="candle native ") as directory:
        check(args.compiler.resolve(), Path(directory).resolve())
