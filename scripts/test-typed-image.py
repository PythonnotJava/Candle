"""Test the typed_data standard library and the image package on both Candle backends."""
import argparse
from io import BytesIO
import os
from pathlib import Path
import subprocess
import tempfile

SDK = Path(__file__).resolve().parents[1]
EXE = ".exe" if os.name == "nt" else ""
CC = SDK / "bin" / ("candlec" + EXE)
ENV = dict(os.environ, CANDLE_LIB=str(SDK / "pkgs"))


def invoke(*args, stress=False):
    """Execute in an isolated child process with optional GC stress."""
    env = ENV.copy()
    if stress:
        env["CANDLE_GC_STRESS"] = "1"
    result = subprocess.run(args, capture_output=True, timeout=180, cwd=SDK, env=env)
    if result.returncode:
        raise RuntimeError(f"{args}: {result.returncode}\n{(result.stdout + result.stderr).decode('utf8', 'replace')}")
    return result.stdout.decode("utf8").strip()


def compile_case(src, directory):
    """Keep generated executables outside the package."""
    exe = directory / (src.stem + EXE)
    invoke(CC, "build", src, "--release", "-o", exe)
    return exe


def cross_check(directory, convert):
    """Pillow independently checks exported pixels and produces external inputs."""
    from PIL import Image
    for ext in ("png", "jpg", "JPEG", "webp", "ico", "bmp", "tiff", "tif"):
        with Image.open(BytesIO((directory / ("out." + ext)).read_bytes())) as img:
            assert img.size == (32, 16)
            pixels = img.convert("RGBA")
            for y in range(16):
                for x in range(32):
                    expected = (137 if (x, y) == (0, 2) else x * 7, y * 13, 99, 128 + x)
                    if img.format == "JPEG":
                        assert pixels.getpixel((x, y))[3] == 255
                    else:
                        assert pixels.getpixel((x, y)) == expected, (ext, x, y)
    assert (directory / "文件.png").is_file()
    pattern = bytes((i * 37 + 91) % 256 for i in range(32 * 32 * 3))
    source = Image.frombytes("RGB", (32, 32), pattern)
    for ext, options in (("jpg", {"quality": 95, "progressive": True}),
                         ("png", {}), ("webp", {"lossless": True}),
                         ("ico", {"sizes": [(32, 32)]}), ("bmp", {}),
                         ("tiff", {"compression": "tiff_lzw"})):
        path = directory / ("external." + ext)
        source.save(path, **options)
        dest = directory / "result.png"
        invoke(convert, path, dest)
        with Image.open(BytesIO(path.read_bytes())) as original, Image.open(BytesIO(dest.read_bytes())) as decoded:
            assert decoded.size == original.size == (32, 32)
            a = original.convert("RGBA").tobytes()
            b = decoded.convert("RGBA").tobytes()
            if ext == "jpg":
                assert sum(abs(i-j) for i, j in zip(a, b)) / len(a) < 4
            else:
                assert a == b, ext
    # Exercise all 36 source/target pairs, including oddball combinations like ICO to TIFF.
    formats = {"png": "PNG", "jpg": "JPEG", "bmp": "BMP", "webp": "WEBP", "ico": "ICO", "tiff": "TIFF"}
    for ext in formats:
        path = directory / ("external." + ext)
        for suffix, expected_format in formats.items():
            target = directory / ("pair-" + ext + "." + suffix)
            invoke(convert, path, target)
            with Image.open(BytesIO(target.read_bytes())) as decoded:
                assert decoded.size == (32, 32) and decoded.format == expected_format, (ext, suffix)
                if "jpg" not in (ext, suffix):
                    assert decoded.convert("RGB").tobytes() == pattern, (ext, suffix)
                decoded.load()
    # Many icon packs contain multiple PNGs, sometimes palette or RGB instead of RGBA.
    for mode in ("RGBA", "P", "RGB"):
        path = directory / ("multi-" + mode + ".ico")
        source.convert(mode).save(path, sizes=[(16, 16), (32, 32)])
        target = directory / ("icon-" + mode + ".png")
        invoke(convert, path, target)
        with Image.open(BytesIO(path.read_bytes())) as ref, Image.open(BytesIO(target.read_bytes())) as out:
            assert ref.size == out.size == (32, 32)
            assert ref.convert("RGBA").tobytes() == out.convert("RGBA").tobytes(), mode
    # Check a Windows bitmap entry and a JPEG whose EXIF orientation swaps axes.
    dib = directory / "dib.ico"
    source.convert("RGBA").save(dib, sizes=[(32, 32)], bitmap_format="bmp")
    invoke(convert, dib, dest)
    with Image.open(BytesIO(dest.read_bytes())) as out:
        assert out.convert("RGB").tobytes() == pattern
    rotated = directory / "rotated.jpg"
    exif = Image.Exif()
    exif[274] = 6
    source.crop((0, 0, 28, 16)).save(rotated, exif=exif)
    invoke(convert, rotated, dest)
    with Image.open(BytesIO(dest.read_bytes())) as out:
        assert out.size == (16, 28)
    print("Pillow interop passed, including 36 conversions, multi-entry and DIB icons, and EXIF rotation")


def main():
    """Validate the installed compiler and both libraries."""
    parser = argparse.ArgumentParser()
    parser.add_argument("--interop", action="store_true", help="also cross-check with Pillow")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="candle-typed-") as tmp:
        base = Path(tmp)
        for case, expected, extra in [
            ("lib/typed_data/tests/buffer_conformance", "typed-data-ok", []),
            ("pkgs/image/tests/codecs", "image-codecs-ok", [tmp + os.sep]),
            ("lib/typed_data/examples/packed", "64", []),
        ]:
            src = SDK / (case + ".candle")
            out = invoke(CC, "run", src, "--backend", "interpreter", "--", *extra)
            assert expected in out, out
            exe = compile_case(src, base)
            out = invoke(exe, *extra, stress=True)
            assert expected in out, out
            print(case, "passed", flush=True)
        convert = compile_case(SDK / "pkgs/image/examples/convert.candle", base)
        invoke(convert, base / "out.png", base / "scaled.ico", "24", "24")
        if args.interop:
            cross_check(base, convert)


if __name__ == "__main__":
    main()
