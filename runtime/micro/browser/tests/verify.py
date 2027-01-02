"""Feed browser-produced machine code to independent target emulators."""

import sys, json, shutil
from pathlib import Path

root = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(root))
from driver import Context, LOCAL
from arm import verify_arm


def verify(board, file):
    ctx = Context(board)
    ctx.out = root / "build" / "pages" / ("test-" + board)
    ctx.out.mkdir(parents=True, exist_ok=True)
    base = root / "build" / "pages" / board
    rv = board == "esp32c3"
    catalog = None
    if file == "device_tools":
        catalog = {"tag": int((LOCAL / "wasm-tag.txt").read_text().strip())}
    (ctx.out / "app.json").write_text(json.dumps({"imports": [], "mcp": catalog}))
    if rv:
        for path in ["bootloader", "partition_table"]:
            shutil.copytree(base / path, ctx.out / path, dirs_exist_ok=True)
        shutil.copy2(base / "flasher_args.json", ctx.out / "flasher_args.json")
    else:
        shutil.copy2(base / "firmware.elf", ctx.out / "firmware.elf")
    shutil.copyfile(
        LOCAL / (board + "-" + file + ".ll.bin"),
        ctx.out / ("candle_micro.bin" if rv else "firmware.bin"),
    )
    print("VERIFY", board, file, flush=True)
    if rv:
        ctx.call("simulate", 8)
    else:
        verify_arm(ctx, catalog)


if __name__ == "__main__":
    cases = ["blink", "async", "stress", "bytes", "parallel", "fixed", "device_tools"]
    default = [
        b + ":" + k
        for b in ("esp32c3", "stm32f103c8", "stm32f103c6")
        for k in (cases[:3] if b.endswith("6") else cases)
    ]
    for item in sys.argv[1:] or default:
        board, name = item.split(":")
        verify(board, name)
