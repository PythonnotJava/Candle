"""Check standard data formats against stale packages and test the YAML consumer."""
import os
from pathlib import Path
import subprocess
import tempfile

SDK = Path(__file__).resolve().parents[1]
SUFFIX = ".exe" if os.name == "nt" else ""
CC = SDK / "bin" / ("candlec" + SUFFIX)


def execute(env, *args):
    """Return standard output, including the diagnostic on failure."""
    result = subprocess.run(args, cwd=SDK, env=env, capture_output=True, timeout=180)
    if result.returncode:
        raise RuntimeError(f"{args} exited with {result.returncode}\n"
                           + (result.stdout + result.stderr).decode("utf8", "replace")[-2000:])
    return result.stdout.decode("utf8").strip()


def main():
    """Run real projects on both backends without producing files in examples."""
    names = ["csv", "toml", "yaml", "xml", "zip"]
    with tempfile.TemporaryDirectory(prefix="candle formats ") as temp:
        scratch = Path(temp)
        for name in names + ["typed_data", "zlib"]:
            stale = scratch / name / "lib"
            stale.mkdir(parents=True)
            for part in (SDK / "lib" / name).rglob("*.candle"):
                target = stale / part.relative_to(SDK / "lib" / name)
                target.parent.mkdir(parents=True, exist_ok=True)
                target.write_text("invalid stale package", encoding="utf8")
        for name in names + ["skill_parser"]:
            roots = str(scratch)
            if name == "skill_parser":
                roots += os.pathsep + str(SDK / "pkgs")
            env = dict(os.environ, CANDLE_LIB=roots)
            source = SDK / "examples" / f"{name}_regression.candle"
            binary = scratch / (name + "_test" + SUFFIX)
            interpreted = execute(env, CC, "run", source, "--backend", "interpreter")
            execute(env, CC, "build", source, "--release", "-o", binary)
            compiled = execute(env, binary)
            if compiled != interpreted or not compiled.endswith(("passed", "-ok")):
                raise RuntimeError((name, interpreted, compiled))
            print(f"{name} passed on both backends", flush=True)


if __name__ == "__main__":
    main()
