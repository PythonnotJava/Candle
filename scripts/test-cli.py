"""CLI regression tests. Use real argv, redirected streams and process exit status."""
import argparse
import os
from pathlib import Path
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
EXT = ".exe" if os.name == "nt" else ""


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--debug", action="store_true")
    parser.add_argument("--offline", action="store_true")
    parser.add_argument("--with-scip", action="store_true")
    parser.add_argument("--bin-dir", type=Path, default=ROOT / "build" / "cli-tests")
    args = parser.parse_args()
    profile = "debug" if args.debug else "release"
    out = args.bin_dir.resolve()
    out.mkdir(parents=True, exist_ok=True)
    compiler = ROOT / "target" / profile / ("candlec" + EXT)
    env = dict(os.environ, CANDLE_GC_STRESS="1")
    for key in ("CANDLE_GREETING", "CANDLE_LIB", "CANDLE_ROOT"):
        env.pop(key, None)
    if args.offline:
        env["CARGO_NET_OFFLINE"] = "true"

    def compile_demo(name):
        src = ROOT / "examples" / (name + ".candle")
        binary = out / (name + EXT)
        result = subprocess.run([compiler, "build", src, "--" + profile, "-o", binary],
                                cwd=ROOT, env=env, capture_output=True, timeout=180)
        if result.returncode:
            raise RuntimeError(result.stderr.decode("utf8", errors="replace")[-2400:])
        return {"interpreter": [compiler, "run", src, "--backend", "interpreter", "--"],
                "native": [binary]}

    def run(prefix, *tokens, code=0, stdin=b"", **settings):
        result = subprocess.run([*prefix, *tokens], input=stdin, env={**env, **settings},
                                capture_output=True, cwd=work, timeout=30)
        stdout, stderr = (s.decode("utf8").replace("\r\n", "\n")
                          for s in (result.stdout, result.stderr))
        if result.returncode != code:
            raise AssertionError((tokens, code, result.returncode, stdout, stderr))
        return stdout, stderr

    with tempfile.TemporaryDirectory(prefix="candle-cli-") as work:
        for backend, prefix in compile_demo("cli_demo").items():
            help_text, err = run(prefix, "greet", "-h")
            assert "Usage: hello greet" in help_text and "--count" in help_text and not err
            assert run(prefix, "--version") == ("hello 1.0\n", "")
            assert run(prefix, "-v", "greet", "-vn2", "-t烛", "--tag=a=b", "--style=hi",
                       "A B", "--", "--name", "", CANDLE_GREETING="hello") == (
                           "[烛,a=b] hi A B\n[烛,a=b] hi --name\n[烛,a=b] hi \n" * 2,
                           "messages=6 verbosity=2\n")
            assert run(prefix, "greet", "世界", CANDLE_GREETING="hi") == ("hi 世界\n", "")
            assert run(prefix, "greet", "world", "--style=hello", CANDLE_GREETING="hi") == (
                "hello world\n", "")
            for invalid in (["greet"], ["greet", "--count", "x", "Bob"],
                            ["greet", "-n1", "-n2", "Bob"], ["greet", "--bad"],
                            ["greet", "-n", "--style", "hi"], ["unknown"], []):
                text, err = run(prefix, *invalid, code=2)
                assert not text and "--help" in err, (invalid, text, err)
            assert run(prefix, "read", stdin=" 中文 🕯 \r\n".encode()) == (" 中文 🕯 \n", "")
            assert run(prefix, "read", stdin=b"\n") == ("\n", "")
            assert run(prefix, "read", stdin=b"no final newline") == ("no final newline\n", "")
            assert run(prefix, "read", code=1) == ("", "")
            print(f"PASS CLI {backend} arguments, validation and redirected streams")

        if args.with_scip:
            model = ROOT / "examples" / "models" / "capacity.pip"
            for backend, prefix in compile_demo("sciple_cli").items():
                dest = Path(work) / ("三次 model " + backend + ".cip")
                for source, flags in ((model, ["--export", dest]), (dest, [])):
                    text, err = run(prefix, "solve", source, "-vt10", *flags)
                    lines = text.splitlines()
                    assert not err and lines[0].endswith(" optimal"), (text, err)
                    values = dict(line.split("=", 1) for line in lines[1:])
                    for name, target in (("x", 3), ("y", 2), ("objective", 5), ("gap", 0)):
                        assert abs(float(values[name]) - target) < 1e-5, values
                # Native CIP export of the mixed-integer nonlinear production
                # example. The objective link and capacity must both survive.
                plant = model.with_name("plant.cip")
                text, err = run(prefix, "solve", plant, "-vt10")
                lines = text.splitlines()
                assert not err and lines[0].endswith(" optimal"), (text, err)
                values = dict(line.split("=", 1) for line in lines[1:])
                for name, target in (("machines", 4), ("speed", 3.75), ("objective", 120.25)):
                    assert abs(float(values[name]) - target) < 1e-5, values
                text, err = run(prefix, "solve", plant, "--threads", "2", "--stats", "--abs-gap", "0")
                values = dict(line.split("=", 1) for line in text.splitlines()[1:])
                assert not err and int(values["threadsUsed"]) == 2 and float(values["wallSeconds"]) > 0, (text, err)
                _, err = run(prefix, "solve", plant, "--threads", "65", code=2)
                assert err
                original = dest.read_bytes()
                _, err = run(prefix, "solve", model, "--export", dest, code=1)
                assert err and dest.read_bytes() == original
                _, err = run(prefix, "solve", model, "--gap=-1", code=2)
                assert err
                print(f"PASS CLI {backend} MINLP solve, export and reimport")

            for backend, prefix in compile_demo("minlp_demo").items():
                for gap in ("0", "0.000001"):
                    text, err = run(prefix, "--threads", "4", "--gap", gap, "--stats")
                    status, *lines = text.splitlines()
                    values = dict(line.split("=", 1) for line in lines)
                    assert not err and values["verified"] == "true", (text, err)
                    assert values["threadsUsed"] == "4" and float(values["gap"]) <= float(gap), text
                    assert status.endswith(" optimal") or (gap != "0" and status.endswith(" gap_limit")), text
                    for name, target in (("q1", 40), ("q2", 40), ("d", 80), ("u", 0), ("m", 2),
                                         ("objective", 3874 / 29)):
                        assert abs(float(values[name]) - target) < 1e-4, values
                print(f"PASS CLI {backend} concurrent gas MINLP and gap limits")


if __name__ == "__main__":
    main()
