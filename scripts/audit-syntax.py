#!/usr/bin/env python3
"""Audit Candle syntax coverage across lexer, parser, AST, backends and templates.

This is a structural drift audit, not a behavioral proof. It intentionally distinguishes:
- source AST variants produced by the parser;
- internal AST variants introduced by compiler rewrites;
- reserved lexer tokens that currently have no parser grammar.

Known gaps must be declared explicitly below. Any new undeclared gap fails the audit.
"""
from pathlib import Path
import re
import sys

ROOT = Path(__file__).resolve().parents[1]

# The `bootstrap/` tree (self-hosting sources) is not shipped in every checkout.
# When it is absent, skip the bootstrap-only checks instead of failing everything.
HAS_BOOTSTRAP = (ROOT / "bootstrap").is_dir()

# Monolithic Bootstrap stage entries must be deterministic products of the shared
# parser frontend plus their stage-specific bodies.
if HAS_BOOTSTRAP:
    sync_result = __import__("subprocess").run(
        [sys.executable, str(ROOT / "scripts/sync-bootstrap-stages.py"), "--check"],
        cwd=ROOT,
        check=False,
    )
    if sync_result.returncode != 0:
        raise SystemExit("Bootstrap generated stage entries are stale")

PATHS = {
    "lexer": ROOT / "crates/candle-lexer/src/lib.rs",
    "bootstrap_lexer": ROOT / "bootstrap/lexer/main.candle",
    "ast": ROOT / "crates/candle-ast/src/lib.rs",
    "semantic": ROOT / "crates/candle-semantic/src/lib.rs",
    "interpreter": ROOT / "crates/candle-interpreter/src/lib.rs",
    "cir": ROOT / "crates/candle-cir/src/lib.rs",
    "token_protocol": ROOT / "spec/BOOTSTRAP_LEXER_PROTOCOL.md",
}
TEXT = {
    name: path.read_text(encoding="utf-8") if path.exists() else ""
    for name, path in PATHS.items()
}
# Compiler stages may be split across modules; audit each complete crate source tree.
for stage in ("parser", "semantic", "interpreter", "cir"):
    stage_sources = sorted((ROOT / f"crates/candle-{stage}/src").rglob("*.rs"))
    TEXT[stage] = "\n".join(path.read_text(encoding="utf-8") for path in stage_sources)

# Lexer tokens intentionally reserved without a parser production.
KNOWN_RESERVED_TOKENS = {
    "ReservedArrow": "token ABI slot 101 for `->`; parser intentionally rejects it because Candle uses `=>`.",
}

# Tokens consumed by lexer infrastructure rather than parser grammar productions.
LEXER_ONLY_TOKENS = {
    "DocComment",
    "Identifier",
    "Integer",
    "Float",
    "String",
    "RawString",
    "FormattedString",
    "Character",
    "Eof",
    "Error",
}

# AST nodes introduced after parsing by closure conversion/lowering preparation.
INTERNAL_EXPRESSIONS = {
    "Closure",
    "CellNew",
    "CellGet",
    "CellSet",
    "ClosureSelf",
    "ClosureCapture",
}

# Active source/spec paths must not reintroduce pre-manifest protocol names.
ACTIVE_PROTOCOL_ROOTS = ("crates", "bootstrap", "scripts", "spec")
ACTIVE_PROTOCOL_SUFFIXES = {".rs", ".candle", ".py", ".ps1", ".md"}


# Source AST contract. Adding/removing a variant requires an explicit manifest update.
SOURCE_STATEMENTS = {
    "Block", "Variable", "Expression", "If", "When", "For", "ForEach",
    "Break", "Continue", "Return", "Yield", "Throw", "Try", "Parallel",
    "ParallelFor", "Signal",
}
SOURCE_EXPRESSIONS = {
    "Integer", "Float", "Bool", "String", "FormattedString", "Character", "Null",
    "Const", "ListLiteral", "MapLiteral", "Name", "Lambda", "NamedArgument",
    "TypeApply", "Member", "SafeMember", "Index", "SafeIndex", "TypeAssert",
    "Group", "Await", "Unary", "Binary", "NullCoalesce", "Conditional",
    "Assignment", "Call", "Postfix",
}


def enum_variants(enum_name: str) -> set[str]:
    match = re.search(rf"pub enum {enum_name}\s*\{{(.*?)\n\}}", TEXT["ast"], re.S)
    if not match:
        raise RuntimeError(f"cannot locate AST enum {enum_name}")
    variants = set()
    for line in match.group(1).splitlines():
        line = line.strip()
        found = re.match(r"([A-Za-z][A-Za-z0-9_]*)\s*(?:\(|\{|,)", line)
        if found:
            variants.add(found.group(1))
    return variants


def token_variants() -> list[str]:
    match = re.search(r"pub enum TokenKind\s*\{(.*?)\n\}", TEXT["lexer"], re.S)
    if not match:
        raise RuntimeError("cannot locate TokenKind")
    result = []
    for line in match.group(1).splitlines():
        found = re.match(r"\s*([A-Za-z][A-Za-z0-9_]*)\s*,", line)
        if found:
            result.append(found.group(1))
    return result


def report_set(title: str, values: set[str]) -> None:
    if values:
        print(f"- {title}: {', '.join(sorted(values))}")


failed = False

# Construct legacy patterns dynamically so this audit file does not match itself.
legacy_diagnostic = re.compile("B" + "L" + r"[0-9]{4}")
legacy_arrow = re.compile(r"(?<![A-Za-z0-9_])Arrow(?![A-Za-z0-9_])|TokenKind::" + "Arrow")
legacy_hits = []
for root_name in ACTIVE_PROTOCOL_ROOTS:
    active_root = ROOT / root_name
    if not active_root.exists():
        continue
    for path in active_root.rglob("*"):
        if not path.is_file() or path.suffix not in ACTIVE_PROTOCOL_SUFFIXES:
            continue
        if path.resolve() == Path(__file__).resolve():
            continue
        text = path.read_text(encoding="utf-8")
        for line_number, line in enumerate(text.splitlines(), 1):
            if legacy_diagnostic.search(line) or legacy_arrow.search(line):
                legacy_hits.append(f"{path.relative_to(ROOT)}:{line_number}: {line.strip()}")
if legacy_hits:
    failed = True
    print("- legacy lexer protocol names found in active files:")
    for hit in legacy_hits:
        print(f"  {hit}")

keywords = dict(re.findall(r'"([^"\n]+)"\s*=>\s*Self::([A-Za-z0-9_]+)', TEXT["lexer"]))
tokens = token_variants()
parser_token_refs = set(re.findall(r"TokenKind::([A-Za-z0-9_]+)", TEXT["parser"]))

# The Bootstrap token dump protocol freezes every Rust TokenKind discriminant.
protocol_entries: dict[int, str] = {}
for line in TEXT["token_protocol"].splitlines():
    cells = [cell.strip() for cell in line.strip().strip("|").split("|")]
    if len(cells) != 4:
        continue
    for index in (0, 2):
        if cells[index].isdigit() and cells[index + 1]:
            token_id = int(cells[index])
            token_name = cells[index + 1]
            if token_id in protocol_entries:
                print(f"- duplicate token protocol ID {token_id}")
                failed = True
            protocol_entries[token_id] = token_name
expected_protocol = {index: name for index, name in enumerate(tokens)}

# Lexer diagnostic codes are also a stable Rust/Bootstrap/document protocol.
rust_lexer_codes = set(re.findall(r'Diagnostic::error\(\s*"([A-Z]+[0-9]{4})"', TEXT["lexer"]))
bootstrap_lexer_codes = set(re.findall(r'LexDiagnostic\(\s*"([A-Z]+[0-9]{4})"', TEXT["bootstrap_lexer"]))
documented_lexer_codes = set()
in_diagnostic_section = False
for line in TEXT["token_protocol"].splitlines():
    if line.startswith("## 3. 诊断代码"):
        in_diagnostic_section = True
        continue
    if in_diagnostic_section and line.startswith("## 4."):
        break
    if in_diagnostic_section:
        match = re.match(r"\|\s*([A-Z]+[0-9]{4})\s*\|", line)
        if match:
            documented_lexer_codes.add(match.group(1))
if HAS_BOOTSTRAP and rust_lexer_codes != bootstrap_lexer_codes:
    failed = True
    print(
        "- Rust/Bootstrap lexer diagnostic mismatch: "
        f"Rust={sorted(rust_lexer_codes)} Bootstrap={sorted(bootstrap_lexer_codes)}"
    )
if rust_lexer_codes != documented_lexer_codes:
    failed = True
    print(
        "- lexer diagnostic protocol mismatch: "
        f"implementation={sorted(rust_lexer_codes)} doc={sorted(documented_lexer_codes)}"
    )

missing_protocol_ids = set(expected_protocol) - set(protocol_entries)
extra_protocol_ids = set(protocol_entries) - set(expected_protocol)
if missing_protocol_ids:
    failed = True
    print("- token protocol missing IDs: " + ", ".join(map(str, sorted(missing_protocol_ids))))
if extra_protocol_ids:
    failed = True
    print("- token protocol has unknown IDs: " + ", ".join(map(str, sorted(extra_protocol_ids))))
for token_id in sorted(set(expected_protocol) & set(protocol_entries)):
    if expected_protocol[token_id] != protocol_entries[token_id]:
        failed = True
        print(
            f"- token protocol mismatch {token_id}: "
            f"Rust={expected_protocol[token_id]} doc={protocol_entries[token_id]}"
        )

symbol_start = tokens.index("LeftParen")
symbol_end = tokens.index("FatArrow") + 1
symbol_tokens = set(tokens[symbol_start:symbol_end])
all_tokens = set(tokens)
unconsumed_tokens = all_tokens - parser_token_refs - LEXER_ONLY_TOKENS
unexpected_unconsumed = unconsumed_tokens - set(KNOWN_RESERVED_TOKENS)
missing_known_gap = set(KNOWN_RESERVED_TOKENS) - unconsumed_tokens
unknown_lexer_only = LEXER_ONLY_TOKENS - all_tokens

if unexpected_unconsumed:
    failed = True
    report_set("undeclared TokenKind values without parser use", unexpected_unconsumed)
if missing_known_gap:
    failed = True
    report_set("stale reserved-token exceptions", missing_known_gap)
if unknown_lexer_only:
    failed = True
    report_set("stale lexer-only token entries", unknown_lexer_only)

unreferenced_keywords = {token for token in keywords.values() if token not in parser_token_refs}
if unreferenced_keywords:
    failed = True
    report_set("keyword tokens without parser use", unreferenced_keywords)

template_files = sorted((ROOT / "grammar_template").rglob("*.candle"))
keyword_template_names = {
    path.stem.removesuffix("_t").removesuffix("_c").lower()
    for path in template_files
    if path.parent.name == "keywords"
}
missing_keyword_templates = {
    keyword for keyword in keywords if keyword.lower() not in keyword_template_names
}
if missing_keyword_templates:
    failed = True
    report_set("keywords without grammar template", missing_keyword_templates)

ast_statements = enum_variants("Statement")
ast_expressions = enum_variants("Expression")
if ast_statements != SOURCE_STATEMENTS:
    failed = True
    report_set("unmanifested Statement variants", ast_statements - SOURCE_STATEMENTS)
    report_set("stale Statement manifest entries", SOURCE_STATEMENTS - ast_statements)
expected_expressions = SOURCE_EXPRESSIONS | INTERNAL_EXPRESSIONS
if ast_expressions != expected_expressions:
    failed = True
    report_set("unmanifested Expression variants", ast_expressions - expected_expressions)
    report_set("stale Expression manifest entries", expected_expressions - ast_expressions)

# Source nodes must be constructed by Parser and explicitly named in all AST-consuming layers.
layers = ("parser", "semantic", "interpreter", "cir")
coverage: dict[str, dict[str, bool]] = {}
for kind, variants in (("Statement", SOURCE_STATEMENTS), ("Expression", SOURCE_EXPRESSIONS)):
    for variant in sorted(variants):
        key = f"{kind}::{variant}"
        coverage[key] = {
            layer: f"{kind}::{variant}" in TEXT[layer]
            for layer in layers
        }
        missing = [layer for layer, present in coverage[key].items() if not present]
        if missing:
            failed = True
            print(f"- {key} missing explicit marker in: {', '.join(missing)}")

print("# Candle syntax structural audit")
print(f"keywords: {len(keywords)}")
print(f"symbol tokens: {len(symbol_tokens)}")
print(f"token ABI entries: {len(protocol_entries)}")
print(f"lexer diagnostic codes: {len(documented_lexer_codes)}")
print(f"legacy protocol references: {len(legacy_hits)}")
print(f"grammar templates: {len(template_files)}")
print(f"source statements: {len(SOURCE_STATEMENTS)}")
print(f"source expressions: {len(SOURCE_EXPRESSIONS)}")
print(f"internal expressions: {len(INTERNAL_EXPRESSIONS)}")
for token, reason in KNOWN_RESERVED_TOKENS.items():
    print(f"KNOWN GAP {token}: {reason}")

if failed:
    print("Syntax audit FAILED.", file=sys.stderr)
    sys.exit(1)
print("Syntax audit PASS: all structural invariants hold; known gaps are explicitly declared.")
