"""Exercise the installed zlib interfaces and exchange real streams with Python."""
import gzip
import os
from pathlib import Path
import random
import subprocess
import tempfile
import zlib

SDK = Path(__file__).resolve().parents[1]
SUFFIX = ".exe" if os.name == "nt" else ""
CC = SDK / "bin" / ("candlec" + SUFFIX)
LIB = SDK / "lib" / "zlib"


def execute(directory, *args, stress=False):
    """Use an independent project with no installed third-party packages."""
    env = dict(os.environ, CANDLE_ROOT=str(SDK), CANDLE_LIB=str(directory / "empty"))
    if stress:
        env["CANDLE_GC_STRESS"] = "1"
    result = subprocess.run(args, cwd=directory, env=env, capture_output=True, timeout=120)
    if result.returncode:
        raise RuntimeError(f"{args} exited with {result.returncode}\n"
                           + (result.stdout + result.stderr).decode("utf8", "replace")[-2000:])
    return result.stdout.decode("utf8").strip().splitlines()


def exchange(root, command):
    """Cover every level, wrappers, several strategies, flushes and preset dictionaries."""
    root.mkdir()
    dictionary = ("常用字段名@Candle\n".encode() + bytes(range(256))) * 140
    source = dictionary[-2000:] + random.Random(123).randbytes(70000) + b"abc\0\xff" * 65536
    (root / "source.bin").write_bytes(source)
    (root / "dictionary.bin").write_bytes(dictionary)
    cases = {}
    strategies = (zlib.Z_DEFAULT_STRATEGY, zlib.Z_FILTERED, zlib.Z_HUFFMAN_ONLY, zlib.Z_RLE, zlib.Z_FIXED)
    for fmt, bits in enumerate((15, 31, -15)):
        for level in range(10):
            name = str(10 * fmt + level)
            enc = zlib.compressobj(level, zlib.DEFLATED, bits, 8, strategies[level % 5])
            (root / f"{name}.python").write_bytes(enc.compress(source) + enc.flush())
            cases[name] = (bits, {})
        if fmt != 1:
            name = f"dict{fmt}"
            enc = zlib.compressobj(9, wbits=bits, zdict=dictionary)
            (root / f"{name}.python").write_bytes(enc.compress(source) + enc.flush())
            cases[name] = (bits, {"zdict": dictionary})
    (root / "members.gz").write_bytes(gzip.compress(source[:1]) + gzip.compress(b"") + gzip.compress(source[1:]))
    actual = execute(root, *command, root)
    expected = [str(zlib.crc32(source)), str(zlib.adler32(source))]
    if actual != expected or (root / "members.plain").read_bytes() != source:
        raise RuntimeError(("checksum or multi-member mismatch", actual, expected))
    for name, (bits, options) in cases.items():
        if (root / f"{name}.plain").read_bytes() != source:
            raise RuntimeError(f"Candle decoded {name} incorrectly")
        dec = zlib.decompressobj(bits, **options)
        data = dec.decompress((root / f"{name}.candle").read_bytes()) + dec.flush()
        if data != source or not dec.eof or dec.unused_data or dec.unconsumed_tail:
            raise RuntimeError(f"Python rejected {name}")
    print(f"{root.name}: {len(cases)} bidirectional cases and concatenated gzip passed", flush=True)


def main():
    """Run public examples, failure paths, GC stress and cross-language tests."""
    with tempfile.TemporaryDirectory(prefix="candle-zlib ") as tmp:
        work = Path(tmp)
        (work / "empty").mkdir()
        for stem, expected in [
            ("examples/basic", ["Hello, Candle! 你好"] * 2 + ["3421780262"]),
            ("examples/stream", ["Hello, Candle!"]),
            ("tests/conformance", ["zlib-ok"]),
            ("tests/interop", None),
        ]:
            source = LIB / (stem + ".candle")
            exe = work / (source.stem + SUFFIX)
            execute(work, CC, "build", source, "--release", "-o", exe)
            interp = [CC, "run", source, "--backend", "interpreter", "--"]
            if expected is None:
                exchange(work / "interpreter", interp)
                exchange(work / "native", [exe])
                continue
            if execute(work, *interp) != expected or execute(work, exe) != expected:
                raise RuntimeError(stem)
            if stem == "tests/conformance" and execute(work, exe, stress=True) != expected:
                raise RuntimeError("GC stress failed")
            print(f"{stem} passed on both backends", flush=True)


if __name__ == "__main__":
    main()
