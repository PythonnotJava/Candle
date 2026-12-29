"""Regenerate deterministic ZIP fixtures used by examples/zip_regression.candle.

Requires Python 3.11+ (stdlib only). Run from any directory:
    python lib/zip/tests/make_fixtures.py
"""
from __future__ import annotations

import binascii
import io
import pathlib
import struct
import zlib
import zipfile

HERE = pathlib.Path(__file__).resolve().parent / "fixtures"
DATE = (2024, 3, 5, 7, 8, 10)


def info(name: str, *, compress: int = zipfile.ZIP_DEFLATED, mode: int = 0o100644,
         level: int | None = None, comment: bytes = b"", extra: bytes = b"") -> zipfile.ZipInfo:
    """Build entry metadata with fixed dates, permissions and compression settings."""
    item = zipfile.ZipInfo(name, DATE)
    item.compress_type = compress
    item.create_system = 3
    item.external_attr = mode << 16
    item.comment = comment
    item.extra = extra
    if level is not None:
        item._compresslevel = level
    return item


def build_basic() -> bytes:
    """Create an archive covering text, raw bytes, directories and Unix links."""
    out = io.BytesIO()
    with zipfile.ZipFile(out, "w") as archive:
        archive.comment = "Archive comment 烛光".encode("utf-8")
        archive.writestr(info("docs/", mode=0o40755, compress=zipfile.ZIP_STORED), b"")
        archive.writestr(
            info("docs/hello.txt", compress=zipfile.ZIP_STORED, comment="hello comment".encode()),
            "Hello, Candle!\n你好，烛光！\n".encode("utf-8"),
        )
        repeated = ("Candle ZIP line with repeated content 烛光\n" * 1800).encode("utf-8")
        archive.writestr(info("data/repeat.txt", level=9), repeated)
        archive.writestr(info("data/empty.txt", level=9), b"")
        archive.writestr(info("data/invalid.bin", compress=zipfile.ZIP_STORED), b"\xff\xfeA")
        archive.writestr(info("中文/目录/文件.txt", level=6), "UTF-8 文件名与内容\n第二行\n".encode("utf-8"))
        archive.writestr(
            info("docs/link-to-hello", compress=zipfile.ZIP_STORED, mode=0o120777),
            b"docs/hello.txt",
        )
        stamp = 1709618890
        extended = struct.pack("<HHBI", 0x5455, 5, 1, stamp)
        archive.writestr(info("docs/timestamped.txt", extra=extended), b"timestamp")
    return out.getvalue()


def build_descriptor() -> bytes:
    """Generate streaming entries whose sizes follow the compressed bytes."""
    class NonSeekable(io.BytesIO):
        """Simulate a write-only stream so ZipFile emits data descriptors."""
        def seekable(self) -> bool:
            """Tell the archive writer that offsets cannot be revisited."""
            return False

        def seek(self, *args, **kwargs):
            """Reject attempts to rewrite an earlier local header."""
            raise io.UnsupportedOperation("not seekable")

        def tell(self):
            """Require the archive writer to track its own position."""
            raise io.UnsupportedOperation("not seekable")

    out = NonSeekable()
    with zipfile.ZipFile(out, "w") as archive:
        archive.writestr(info("streamed.txt", level=6), ("streamed data " * 500).encode())
    return out.getvalue()


def build_cp437() -> bytes:
    """Encode a legacy filename using the original CP437 byte sequence."""
    out = io.BytesIO()
    with zipfile.ZipFile(out, "w") as archive:
        archive.comment = b"caf\x82"
        archive.writestr(info("cafe/naive.txt"), b"cp437 name")
    # Replace the ASCII placeholder with equal-length CP437 bytes in both headers.
    return out.getvalue().replace(b"cafe/naive.txt", b"caf\x82/na\x8bve.txt")


def build_unicode_extra() -> bytes:
    """Provide a Unicode path extension for a legacy header name."""
    out = io.BytesIO()
    raw_name = b"old.txt"
    utf8_name = "新名字.txt".encode("utf-8")
    payload = struct.pack("<BI", 1, binascii.crc32(raw_name) & 0xFFFFFFFF) + utf8_name
    extra = struct.pack("<HH", 0x7075, len(payload)) + payload
    with zipfile.ZipFile(out, "w") as archive:
        archive.writestr(info("old.txt", compress=zipfile.ZIP_STORED, extra=extra), b"renamed")
    return out.getvalue()


def build_zip64() -> bytes:
    """Use ZIP64 sentinels, extended fields and an end record in a small file."""
    # Entry-level ZIP64 extra with sentinel 32-bit fields.
    data = b"entry level zip64"
    extra_payload = struct.pack("<QQQ", len(data), len(data), 0)
    extra = struct.pack("<HH", 0x0001, len(extra_payload)) + extra_payload
    raw = io.BytesIO()
    with zipfile.ZipFile(raw, "w") as archive:
        archive.writestr(info("zip64-entry.txt", compress=zipfile.ZIP_STORED, extra=extra), data)
    blob = bytearray(raw.getvalue())
    eocd = blob.rfind(b"PK\x05\x06")
    assert eocd >= 0
    central_size = struct.unpack_from("<I", blob, eocd + 12)[0]
    central_offset = struct.unpack_from("<I", blob, eocd + 16)[0]
    # Patch the first central entry's compressed size, uncompressed size and offset.
    assert blob[central_offset:central_offset + 4] == b"PK\x01\x02"
    struct.pack_into("<I", blob, central_offset + 20, 0xFFFFFFFF)
    struct.pack_into("<I", blob, central_offset + 24, 0xFFFFFFFF)
    struct.pack_into("<I", blob, central_offset + 42, 0xFFFFFFFF)
    # Now rewrite EOCD as a ZIP64 archive (one record plus locator before classic EOCD).
    count = struct.unpack_from("<H", blob, eocd + 10)[0]
    record_offset = len(blob[:eocd])
    record = struct.pack(
        "<I Q H H I I Q Q Q Q",
        0x06064B50, 44, 45, 45, 0, 0, count, count, central_size, central_offset,
    )
    locator = struct.pack("<I I Q I", 0x07064B50, 0, record_offset, 1)
    classic = bytearray(blob[eocd:])
    struct.pack_into("<HHHHII", classic, 4, 0, 0, 0xFFFF, 0xFFFF, 0xFFFFFFFF, 0xFFFFFFFF)
    return bytes(blob[:eocd]) + record + locator + bytes(classic)


def build_unsupported() -> bytes:
    """Create entries with encryption, an unsupported method or a bad checksum."""
    raw = io.BytesIO()
    with zipfile.ZipFile(raw, "w") as archive:
        archive.writestr(info("encrypted.txt", compress=zipfile.ZIP_STORED), b"secret")
        archive.writestr(info("unsupported.bin", compress=zipfile.ZIP_STORED), b"method")
        archive.writestr(info("corrupt.txt", compress=zipfile.ZIP_STORED), b"crc check")
    blob = bytearray(raw.getvalue())
    eocd = blob.rfind(b"PK\x05\x06")
    central_offset = struct.unpack_from("<I", blob, eocd + 16)[0]
    count = struct.unpack_from("<H", blob, eocd + 10)[0]
    pos = central_offset
    for _ in range(count):
        assert blob[pos:pos + 4] == b"PK\x01\x02"
        name_len, extra_len, comment_len = struct.unpack_from("<HHH", blob, pos + 28)
        name = bytes(blob[pos + 46:pos + 46 + name_len])
        local = struct.unpack_from("<I", blob, pos + 42)[0]
        if name == b"encrypted.txt":
            flags = struct.unpack_from("<H", blob, pos + 8)[0] | 1
            struct.pack_into("<H", blob, pos + 8, flags)
            local_flags = struct.unpack_from("<H", blob, local + 6)[0] | 1
            struct.pack_into("<H", blob, local + 6, local_flags)
        elif name == b"unsupported.bin":
            struct.pack_into("<H", blob, pos + 10, 12)
            struct.pack_into("<H", blob, local + 8, 12)
        elif name == b"corrupt.txt":
            struct.pack_into("<I", blob, pos + 16, 0x12345678)
        pos += 46 + name_len + extra_len + comment_len
    return bytes(blob)


def build_backslash() -> bytes:
    """Exercise normalization of Windows path separators in member names."""
    out = io.BytesIO()
    with zipfile.ZipFile(out, "w") as archive:
        archive.writestr(info("win/sub/file.txt"), b"normalized path")
    return out.getvalue().replace(b"win/sub/file.txt", b"win\\sub\\file.txt")


def build_inflate() -> None:
    """Write raw stored, fixed and dynamic streams and their reference payload."""
    folder = HERE / "inflate"
    folder.mkdir(exist_ok=True)
    plain = ("Candle raw DEFLATE sample: 烛光 ZIP。\n" * 2600 + "tail-1234567890\n").encode("utf-8")
    (folder / "expected.bin").write_bytes(plain)
    variants = {
        "stored.deflate": (0, zlib.Z_DEFAULT_STRATEGY),
        "fixed.deflate": (6, zlib.Z_FIXED),
        "dynamic.deflate": (9, zlib.Z_DEFAULT_STRATEGY),
    }
    for name, (level, strategy) in variants.items():
        compressor = zlib.compressobj(level, zlib.DEFLATED, -15, 8, strategy)
        (folder / name).write_bytes(compressor.compress(plain) + compressor.flush())


def main() -> None:
    """Regenerate the deterministic suite only when this script is invoked directly."""
    HERE.mkdir(parents=True, exist_ok=True)
    (HERE / "basic.zip").write_bytes(build_basic())
    (HERE / "prefixed.zip").write_bytes(b"MZ\x90\x00fake-self-extractor-stub\x00" + build_basic())
    (HERE / "descriptor.zip").write_bytes(build_descriptor())
    (HERE / "cp437.zip").write_bytes(build_cp437())
    (HERE / "unicode_extra.zip").write_bytes(build_unicode_extra())
    (HERE / "zip64.zip").write_bytes(build_zip64())
    (HERE / "unsupported.zip").write_bytes(build_unsupported())
    (HERE / "backslash.zip").write_bytes(build_backslash())
    build_inflate()
    print("ZIP fixtures regenerated in", HERE)


if __name__ == "__main__":
    main()
