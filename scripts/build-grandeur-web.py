"""Bundle the three Grandeur demos and only the assets their examples use."""
import argparse
import os
import shutil
import subprocess
from pathlib import Path

SDK = Path(__file__).resolve().parents[1]
GRANDEUR = SDK / "pkgs/grandeur"
EXAMPLES = GRANDEUR / "examples"
DEMOS = {
    ".": EXAMPLES / "grandeur/grandeur_gallery.candle",
    "chart": EXAMPLES / "chart/gallery.candle",
    "llm": EXAMPLES / "grandeur_llm/dashboard.candle",
}
ASSETS = (
    GRANDEUR / "assets/grandeur-256.png",
    EXAMPLES / "example.md",
    *(EXAMPLES / "grandeur/assets" / name for name in
      ("test_anim.gif", "test_video.mp4", "test_audio.wav", "test_jpg.jpg")),
    *(EXAMPLES / "grandeur/gallery/assets" / name for name in
      ("equipment.png", "permeation.png", "pipeline.png", "transport.png")),
)


def build(out, compiler, threads=1):
    env = dict(os.environ, CANDLE_LIB=str(SDK / "pkgs"))
    for name, example in DEMOS.items():
        subprocess.run([compiler, "build", example, "--target", "web", "--release",
                        "--threads", str(threads), "-o", out / name], env=env, cwd=SDK, check=True)
    assets = out / "assets"
    assets.mkdir(exist_ok=True)
    for path in ASSETS:
        shutil.copyfile(path, assets / path.name)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--compiler", type=Path, default=SDK / "bin/candlec.exe")
    parser.add_argument("--out", type=Path, default=SDK / "release/grandeur")
    parser.add_argument("--threads", type=int, default=1)
    args = parser.parse_args()
    build(args.out.resolve(), args.compiler.resolve(), args.threads)
