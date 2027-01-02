"""Zip just the self-contained GitHub Pages site. The index belongs at its root."""

from pathlib import Path
from zipfile import ZipFile, ZIP_DEFLATED

base = Path(__file__).resolve().parent
site = base / "site"
archive = base / "Candle-Micro-Pages.zip"
assets = set(
    """index.html .nojekyll mark.svg NOTICE.txt style.css app.js art.js wire.js flash.js
worker.js compiler.wasm sdk.json examples.json esp32c3-boot.rom esp32c3-part.rom
sim-2048.wasm sim-6144.wasm sim-24576.wasm""".split()
)
# The worker bundles the backend. Its original JS modules are used by the tests.
for name in ("esp32c3", "esp32c3-adc", "stm32f103c6", "stm32f103c8"):
    assets.update([name + ".json", name + ".rom"])
with ZipFile(archive, "w", ZIP_DEFLATED, compresslevel=9) as z:
    for filename in sorted(assets):
        file = site / filename
        if file.is_symlink() or not file.is_file():
            raise ValueError(filename)
        z.write(file, filename)
with ZipFile(archive) as z:
    assert z.testzip() is None and set(z.namelist()) == assets
    print(
        len(assets),
        "assets,",
        sum(item.file_size for item in z.infolist()),
        "bytes uncompressed,",
        archive.stat().st_size,
        "bytes packed",
    )
