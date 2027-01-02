"""Install Candle Micro's private Windows toolchain. Does not touch a board."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tarfile
import urllib.request
import zipfile

ROOT = Path(__file__).resolve().parent
LOCAL = ROOT / ".local"
IDF = LOCAL / "esp-idf-v5.4.2"
VENV = LOCAL / "venv"
PY = VENV / "Scripts/python.exe"
IDF_URL = (
    "https://github.com/espressif/esp-idf/releases/download/v5.4.2/esp-idf-v5.4.2.zip"
)
IDF_SHA = "5fd4eb083a8a5007af4ea28bd04f0d595c9d310b86ad4321d9dd72fbaac2bcd2"


def command(*argv):
    subprocess.run(list(map(str, argv)), cwd=ROOT, check=True)


def checksum(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def download(url, digest):
    output = LOCAL / url.rsplit("/", 1)[-1]
    if output.is_file() and checksum(output) == digest:
        return output
    temp = output.with_suffix(output.suffix + ".part")
    print("Downloading", output.name, flush=True)
    for uri in dict.fromkeys(
        [url, url.replace("github.com/", "dl.espressif.com/github_assets/")]
    ):
        try:
            with urllib.request.urlopen(uri, timeout=90) as src, temp.open("wb") as dst:
                shutil.copyfileobj(src, dst, 1024 * 1024)
            if checksum(temp) != digest:
                raise OSError("archive checksum mismatch")
            temp.replace(output)
            return output
        except OSError as e:
            print(e, file=sys.stderr)
    raise SystemExit(
        "Download failed. Place the verified archive in " + str(LOCAL) + " and retry."
    )


def expand(path, dest):
    dest.mkdir(exist_ok=True, parents=True)
    if path.suffix == ".zip":
        with zipfile.ZipFile(path) as z:
            for name in z.namelist():
                if name.startswith("esp-idf-") and any(
                    "/" + k + "/" in name for k in ("examples", "docs", ".git")
                ):
                    continue
                z.extract(name, dest)
    else:
        with tarfile.open(path) as f:
            f.extractall(dest, filter="data")


def install_esp():
    if not (IDF / "tools/tools.json").exists():
        expand(download(IDF_URL, IDF_SHA), LOCAL)
    tools = {
        t["name"]: t["versions"][0]
        for t in json.loads((IDF / "tools/tools.json").read_text("utf-8"))["tools"]
    }
    for key, host, dest, check in [
        (
            "riscv32-esp-elf",
            "win64",
            LOCAL,
            "riscv32-esp-elf/bin/riscv32-esp-elf-gcc.exe",
        ),
        ("esp-rom-elfs", "any", LOCAL / "rom", "esp32c3_rev0_rom.elf"),
        (
            "qemu-riscv32",
            "win64",
            LOCAL / "emulator",
            "qemu/bin/qemu-system-riscv32.exe",
        ),
    ]:
        item = tools[key][host]
        if not (dest / check).exists():
            expand(download(item["url"], item["sha256"]), dest)
        if not (dest / check).exists():
            raise SystemExit("Missing tool: " + str(dest / check))
    constraints = LOCAL / "espidf.constraints.v5.4.txt"
    if not constraints.exists():
        urllib.request.urlretrieve(
            "https://dl.espressif.com/dl/esp-idf/espidf.constraints.v5.4.txt",
            constraints,
        )
    command(
        PY,
        "-m",
        "pip",
        "install",
        "-c",
        constraints,
        "-r",
        IDF / "tools/requirements/requirements.core.txt",
        "esptool>=4.8,<5",
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--esp", action="store_true", help="install ESP-IDF, cross compiler and QEMU"
    )
    parser.add_argument(
        "--verify",
        action="store_true",
        help="check an existing installation without downloads",
    )
    args = parser.parse_args()
    if os.name != "nt" or sys.version_info < (3, 12):
        raise SystemExit("Use Windows x64 with Python 3.12+")
    from_source = (ROOT / "Cargo.toml").is_file() and (ROOT.parent.parent / "crates/candle-cli").is_dir()
    dest = ROOT / "bin/candlem.exe"
    if not from_source and not dest.is_file():
        raise SystemExit("Missing runtime/micro/bin/candlem.exe. Extract the complete SDK.")
    for name in (["cargo"] if from_source and not args.verify else []) + ["clang", "llvm-nm", "llvm-size", "llvm-objcopy"] + (
        ["cmake"] if args.esp else []
    ):
        if not shutil.which(name):
            raise SystemExit("Missing " + name + " on PATH")
    if not args.verify:
        LOCAL.mkdir(exist_ok=True)
        if not PY.exists():
            command(sys.executable, "-m", "venv", VENV)
        command(
            PY, "-m", "pip", "install", "pyyaml", "pyserial", "ninja", "unicorn>=2.1,<3"
        )
        if args.esp:
            install_esp()
        if from_source:
            command("cargo", "build", "--release", "--locked")
            (ROOT / "bin").mkdir(exist_ok=True)
            built = ROOT / "target/release/candlem.exe"
            if not dest.is_file() or checksum(dest) != checksum(built):
                shutil.copy2(built, dest)
    command(PY, "-m", "pip", "check")
    command(PY, "-c", "import yaml,serial,unicorn")
    if args.esp:
        for p in (
            IDF / "tools/tools.json",
            LOCAL / "riscv32-esp-elf/bin/riscv32-esp-elf-gcc.exe",
            LOCAL / "emulator/qemu/bin/qemu-system-riscv32.exe",
            LOCAL / "rom/esp32c3_rev0_rom.elf",
        ):
            if not p.is_file():
                raise SystemExit("Missing " + str(p))
        command(PY, "-c", "import esptool")
    command(ROOT / "bin/candlem.exe", "version")


if __name__ == "__main__":
    main()
