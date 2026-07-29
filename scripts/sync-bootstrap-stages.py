#!/usr/bin/env python3
"""Generate or verify monolithic Bootstrap build inputs from split sources.

Candle source-module linking is not available yet. Maintainable sources therefore
live in small files under bootstrap/, while this script deterministically emits
single-file Stage 0 inputs under build/bootstrap/generated/.
"""

from __future__ import annotations

import argparse
from dataclasses import dataclass
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
PARSER_PARTS = ROOT / "bootstrap/parser/parts"
GENERATED = ROOT / "build/bootstrap/generated"
FRONTEND_END_MARKER = "\nfinal class AstDumpFrame {"


@dataclass(frozen=True)
class Stage:
    name: str
    body: Path | None
    target: Path


STAGES = {
    "parser": Stage("Parser", None, GENERATED / "parser.candle"),
    "semantic": Stage(
        "Semantic",
        ROOT / "bootstrap/semantic/semantic.candle",
        GENERATED / "semantic.candle",
    ),
    "cir": Stage(
        "CIR",
        ROOT / "bootstrap/cir/cir.candle",
        GENERATED / "cir.candle",
    ),
}


def parser_source() -> str:
    parts = sorted(PARSER_PARTS.glob("*.candle"))
    if not parts:
        raise SystemExit("Bootstrap Parser parts are missing")
    return "".join(part.read_text(encoding="utf-8") for part in parts)


def parser_frontend(parser: str) -> str:
    if FRONTEND_END_MARKER not in parser:
        raise SystemExit("Bootstrap Parser frontend marker missing")
    return parser.split(FRONTEND_END_MARKER, 1)[0].rstrip() + "\n\n"


def render(stage: Stage, parser: str, frontend: str) -> str:
    part_list = ", ".join(
        part.relative_to(ROOT).as_posix() for part in sorted(PARSER_PARTS.glob("*.candle"))
    )
    if stage.body is None:
        source = parser
        sources = part_list
    else:
        source = frontend + stage.body.read_text(encoding="utf-8")
        sources = f"{part_list} + {stage.body.relative_to(ROOT).as_posix()}"
    script_rel = Path(__file__).relative_to(ROOT).as_posix()
    header = (
        f"/// GENERATED monolithic Bootstrap {stage.name} build input.\n"
        f"/// Sources: {sources}\n"
        f"/// Regenerate with {script_rel} {stage.name.lower()}.\n\n"
    )
    return header + source


def sync(stage: Stage, parser: str, frontend: str, check: bool) -> bool:
    expected = render(stage, parser, frontend)
    actual = stage.target.read_text(encoding="utf-8") if stage.target.exists() else ""
    relative = stage.target.relative_to(ROOT).as_posix()
    if check:
        if actual != expected:
            print(f"STALE {relative}")
            return False
        print(f"CURRENT {relative}")
        return True
    stage.target.parent.mkdir(parents=True, exist_ok=True)
    stage.target.write_text(expected, encoding="utf-8", newline="")
    print(f"UPDATED {relative}")
    return True


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("stages", nargs="*", choices=sorted(STAGES))
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()

    parser_text = parser_source()
    frontend = parser_frontend(parser_text)
    stages = args.stages or sorted(STAGES)
    ok = all(sync(STAGES[name], parser_text, frontend, args.check) for name in stages)
    return 0 if ok else 1


if __name__ == "__main__":
    raise SystemExit(main())
