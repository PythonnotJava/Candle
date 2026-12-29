"""Run the self-contained XML 1.0 acceptance subset of W3C XML TS 20130923.

Supply the unmodified xmlts20130923.zip from https://www.w3.org/XML/Test/.
This does not test canonical output, DTD validity or external resource loading.
"""
import argparse
import collections
import json
import os
from pathlib import Path
import posixpath
import re
import subprocess
import tempfile
import zipfile

ROOT = Path(__file__).resolve().parents[1]
EXT = ".exe" if os.name == "nt" else ""


def cases(archive):
    # The W3C catalogue references nested catalogues through a DTD. Read
    # their metadata directly without invoking an external entity resolver.
    manifest = archive.read("xmlconf/xmlconf.xml").decode("utf8")
    catalogs = re.findall(r'<!ENTITY\s+[\w.-]+\s+SYSTEM\s+"([\w./-]*\.xml)"', manifest)
    for catalog in catalogs:
        if "1.1" in catalog:
            continue
        path = "xmlconf/" + catalog
        text = archive.read(path).decode("utf8")
        for tag in re.findall(r"<TEST\s+([^>]+)>", re.sub(r"(?s)<!--.*?-->", "", text)):
            test = dict(re.findall(r'([A-Z]+)\s*=\s*"([^"]*)"', tag))
            if test.get("TYPE") not in ("valid", "not-wf") or test.get("ENTITIES", "none") != "none":
                continue
            if test.get("NAMESPACE") == "no" or test.get("VERSION") == "1.1":
                continue
            if "EDITION" in test and "5" not in test["EDITION"]:
                continue
            uri = posixpath.normpath(posixpath.join(posixpath.dirname(path), test["URI"]))
            yield test["TYPE"], uri


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("suite", type=Path)
    parser.add_argument("--debug", action="store_true")
    args = parser.parse_args()
    profile = "debug" if args.debug else "release"
    compiler = ROOT / "target" / profile / ("candlec" + EXT)
    source = ROOT / "lib/xml/tests/conformance.candle"
    output = ROOT / "build/xml"
    output.mkdir(exist_ok=True, parents=True)
    binary = output / ("conformance" + EXT)
    env = dict(os.environ, CANDLE_LIB=str(ROOT / "pkgs"), CANDLE_ROOT=str(ROOT))
    # Native compilation refreshes the runtime on demand. Also refresh the
    # interpreter first so both runs always use the same parser revision.
    cargo = ["cargo", "build", "--locked", "-p", "candle-cli", "-p", "candle-runtime"]
    if not args.debug:
        cargo.append("--release")
    subprocess.run(cargo, env=env, cwd=ROOT, timeout=240, check=True)
    build = subprocess.run([compiler, "build", source, "--" + profile, "-o", binary],
                           env=env, cwd=ROOT, capture_output=True, timeout=180)
    if build.returncode:
        raise RuntimeError(build.stderr.decode("utf8", errors="replace")[-2500:])

    failed = 0
    with tempfile.TemporaryDirectory() as directory, zipfile.ZipFile(args.suite) as archive:
        samples = list(cases(archive))
        counts = collections.Counter(kind for kind, _ in samples)
        if counts != {"valid": 562, "not-wf": 715}:
            raise ValueError(f"unexpected XML TS 20130923 catalogue counts: {counts}")
        paths = []
        for i, (_, name) in enumerate(samples):
            # Never use archive-controlled filenames on disk.
            path = Path(directory) / f"{i}.xml"
            path.write_bytes(archive.read(name))
            paths.append(path.name)
        for backend, cmd in (("interpreter", [compiler, "run", source, "--backend", "interpreter"]),
                             ("native", [binary])):
            result = subprocess.run(cmd, cwd=directory, input="\n".join(paths) + "\n",
                                    capture_output=True, text=True, encoding="utf8", env=env, timeout=180)
            if result.returncode:
                raise RuntimeError(result.stderr[-2500:])
            lines = result.stdout.rstrip("\n").split("\n")
            if len(lines) != len(samples):
                raise ValueError(f"{backend} returned {len(lines)} results for {len(samples)} cases")
            passed = collections.Counter()
            for (kind, name), line in zip(samples, lines):
                reader, document, write = json.loads(line)
                valid = kind == "valid"
                if valid == (reader is None) == (document is None) and write is None:
                    passed[kind] += 1
                else:
                    failed += 1
                    print(backend, kind, name, "reader", reader, "document", document, "round trip", write)
            print(backend, "accepted and round-tripped valid", passed["valid"], "/", counts["valid"],
                  "rejected not-wf", passed["not-wf"], "/", counts["not-wf"])
    return int(failed != 0)


if __name__ == "__main__":
    raise SystemExit(main())
