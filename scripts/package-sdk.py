"""Create a local SDK preview from an installed Windows x64 source tree."""
from pathlib import Path
import hashlib
import subprocess
from zipfile import ZipFile, ZIP_DEFLATED, ZipInfo

ROOT = Path(__file__).resolve().parents[1]
PREVIEW = ROOT / "release/preview"
TOOLS = {"bin/candle.exe", "bin/candlec.exe", "bin/candle_runtime.lib", "bin/candle_runtime_wasm.lib"}
DOCS = {
    "LICENSE", "README.md", "README.zh-CN.md", "assets/logo/logo.png",
    "candle.json", "keywords.txt", "grammar_template/pkgs/README.md",
    "grammar_template/pkgs/SKILL.md.templ", "tools/candle/README.md",
    "spec/NATIVE_BUILD.md", "spec/DEVTOOLS.md", "spec/WEB.md",
    "scripts/README.md", "scripts/serve-web.py", "scripts/build-native-package.ps1",
    "scripts/prepare-packages.ps1", "include/candle/abi.rs", "include/candle/extension.rs",
    "runtime/web/NOTICE.txt",
}

def standard_library():
    files = subprocess.check_output(["git", "ls-files", "--cached", "--others", "--exclude-standard", "-z", "--", "lib"], cwd=ROOT)
    for item in files.decode("utf-8").split("\0"):
        path = Path(item)
        if not item or set(path.parts) & {"tests", "examples", "benchmarks", "build", "target"}:
            continue
        if path.suffix in {".candle", ".js"} or path.name in {"README.md", "CONSOLE.md", "WEBSOCKET.md", "SPARSE.md"}:
            yield path.as_posix()

def embedded():
    """Include the installed Micro driver, platform sources and static web IDE."""
    base = ROOT / "runtime/micro"
    for name in ("bin/candlem.exe", "README.md", "driver.py", "bridge.py", "studio.py",
                 "lower.py", "setup.py", "browser/README.md"):
        yield (base / name).relative_to(ROOT).as_posix()
    for folder in ("adapters", "boards", "examples", "lib", "platforms", "runtime", "web", "browser/site"):
        for path in (base / folder).rglob("*"):
            if not path.is_file() or path.is_symlink() or set(path.parts) & {"__pycache__", "target", "build", ".local", ".git"}:
                continue
            if path.name in {"CMakeLists.txt", "defaults", ".nojekyll", "NOTICE.txt", "SKILL.md"} or path.suffix in {
                ".py", ".candle", ".json", ".c", ".h", ".ld", ".html", ".css", ".js", ".svg", ".rom", ".wasm"
            }:
                yield path.relative_to(ROOT).as_posix()

def package():
    files = TOOLS | DOCS | set(standard_library()) | set(embedded())
    for file in files:
        if not (ROOT/file).is_file():
            raise FileNotFoundError(file)
    for exe in ["candle", "candlec"]:
        print(subprocess.check_output([ROOT/"bin"/(exe+".exe"), "--version"], text=True).strip())
    PREVIEW.mkdir(parents=True, exist_ok=True)
    output = PREVIEW/"Candle-windows-x86_64.zip"
    temporary = output.with_suffix(".tmp")
    with ZipFile(temporary, "w", ZIP_DEFLATED, compresslevel=9) as archive:
        for name in sorted(files):
            info = ZipInfo(name)
            info.create_system = 0
            archive.writestr(info, (ROOT/name).read_bytes(), compress_type=ZIP_DEFLATED, compresslevel=9)
    with ZipFile(temporary) as archive:
        assert archive.testzip() is None
        assert set(archive.namelist()) == files
        assert {p for p in files if p.startswith("bin/")} == TOOLS
        size = sum(f.file_size for f in archive.infolist())
    temporary.replace(output)
    sha = hashlib.sha256(output.read_bytes()).hexdigest()
    output.with_suffix(".zip.sha256").write_text(f"{sha}  {output.name}\n", encoding="ascii")
    print(f"{len(files)} entries, {output.stat().st_size} bytes zipped, {size} bytes unpacked")
    print(output, sha)

if __name__ == "__main__":
    package()
