"""Check Candle Media and Grandeur on Windows with no external decoders on PATH."""
import argparse
import json
import os
from pathlib import Path
import struct
import subprocess
import tempfile
import wave

ROOT = Path(__file__).resolve().parents[1]
DEMO = ROOT / "examples/grandeur"


def regression(cc, work, variants, video):
    env = dict(os.environ, CANDLE_ROOT=str(cc.parent.parent), CANDLE_LIB=str(ROOT / "pkgs"),
               CANDLE_AUDIO_FIXTURE=str(DEMO / "assets/test_audio.wav"))
    # Keep the toolchain on PATH only for building. Every tested binary,
    # including the interpreter, runs with the system directory alone.
    system = str(Path(os.environ["SystemRoot"]) / "System32")
    for name in ("ffmpeg.exe", "ffprobe.exe"):
        assert not (Path(system) / name).exists()
    def run(*cmd, build=False, mode="auto"):
        settings = dict(env, CANDLE_AUDIO_BACKEND=mode)
        if not build:
            settings["PATH"] = system
        p = subprocess.run(cmd, cwd=work, env=settings, capture_output=True, timeout=150,
                           text=True, encoding="utf8", errors="replace")
        assert p.returncode == 0, (p.returncode, p.stdout[-1200:], p.stderr[-1600:])
        return p.stdout

    env.pop("CANDLE_NO_CACHE", None)
    # Switching only a reachable external call must update the linkage on
    # cold builds, cache hits and edits of a file with the same stem.
    tiny = work / "reachability.candle"
    manifest = work / "build/release/reachability/reachability.native.cache"
    sizes = []
    for body, uses_audio in [
        ("", False),
        ("import cmedia;", False),
        ("import grandeur.abstraction.ffi;", True),
    ]:
        line = 'print(grandeur_audio_waveform("missing.wav",16));' if uses_audio else 'print(1);'
        tiny.write_text(body + ' int main(){' + line + 'return 0;}', encoding="utf8")
        run(cc, "build", tiny, "--release", "-o", "tiny.exe", build=True)
        assert json.loads(manifest.read_bytes()[32:])["audio"] == uses_audio
        if uses_audio:
            run(cc, "build", tiny, "--release", "-o", "tiny.exe", build=True)
        sizes.append((work / "tiny.exe").stat().st_size)
    assert sizes[0] == sizes[1]
    print(f"PASS reachable audio linkage, plain executable {sizes[0]} bytes", flush=True)
    audio = ROOT / "examples/cmedia_regression.candle"
    media = DEMO / "media_regression.candle"
    clip = DEMO / "assets/test_video.mp4"
    assert "cmedia-regression-ok" in run(cc, "run", audio, "--backend", "interpreter")
    print("PASS interpreter workflow", flush=True)
    opposite = work / "opposite stereo.wav"
    with wave.open(str(opposite), "wb") as f:
        f.setparams((2, 2, 48000, 0, "NONE", "not compressed"))
        f.writeframes(struct.pack("<hh", 24576, -24576) * 48000)
    api = work / "build/cmedia_candle_regression"
    sources = ["from-mp3.wav", "from-mp3.mp3", "from-mp3.aac", "from-mp3.m4a",
               "audio-only.mp4", "audio-only.mkv"]
    for mode in (["auto", "system", "portable"] if variants else ["auto"]):
        run(cc, "build", audio, "--release", "-o", "audio.exe", build=True, mode=mode)
        assert "cmedia-regression-ok" in run(work / "audio.exe", mode=mode)
        run(cc, "build", media, "--release", "--grandeur", "cpu", "-o", "gui.exe",
            build=True, mode=mode)
        inputs = sources + ([] if mode == "system" else ["from-mp3.flac", "from-mp3.ogg"])
        dest = work / (mode + ".png")
        output = run(work / "gui.exe", clip, dest, opposite, *(api / f for f in inputs), mode=mode)
        assert "media-ok" in output
        data = dest.read_bytes()
        assert data.startswith(b"\x89PNG\r\n\x1a\n") and struct.unpack(">II", data[16:24]) == (748,308)
        assert len(data)>10000
        print(f"PASS {mode}: {len(inputs)} formats, opposite stereo, seek, resize, shared cache, PNG", flush=True)
    if video:
        assert "media-ok" in run(work / "gui.exe", video, work / "preview.png", video)
        print("PASS preview and waveform of the same local video")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--compiler", type=Path, default=ROOT / "bin/candlec.exe")
    parser.add_argument("--variants", action="store_true", help="also test system and portable SDKs")
    parser.add_argument("--video", type=Path, help="optional local MP4 with a decodable audio track")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="Candle Media ") as tmp:
        regression(args.compiler.resolve(), Path(tmp), args.variants, args.video.resolve() if args.video else None)
