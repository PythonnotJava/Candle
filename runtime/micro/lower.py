"""Micro ABI pass for static UTF-8 literals, with no target-dependent pointer arithmetic."""

import re

literal = re.compile(
    r'^(@\.candle\.str\.\d+) = private unnamed_addr constant \[(\d+) x i8\] (c".*"), align 1$'
)
addr = re.compile(
    r"^  (%str_data_\d+) = getelementptr inbounds \[\d+ x i8\], ptr (@\.candle\.str\.\d+), i64 0, i64 0$"
)
create = re.compile(
    r"^  (%v\d+) = call ptr @candle_rt_string_from_utf8\(ptr (%str_data_\d+), i64 (\d+)\)$"
)


def literals(path):
    # Keep the original globals for nonstandard uses and let LLVM eliminate
    # those it no longer needs. Use only exact, locally verified def/use pairs.
    globals = {}
    refs = {}
    out = []
    for line in path.read_text(encoding="utf-8").splitlines():
        m = literal.fullmatch(line)
        if m:
            sym, count, value = m.groups()
            n = int(count) - 1
            array = f"[{count} x i8]"
            globals[sym] = n
            out.append(
                f"{sym}.rom = private unnamed_addr constant {{i32, {array}}} {{i32 {n}, {array} {value}}}, align 4"
            )
        if line.startswith("define "):
            refs.clear()
        m = addr.fullmatch(line)
        if m:
            refs[m[1]] = m[2]
        m = create.fullmatch(line)
        if m and globals.get(refs.get(m[2])) == int(m[3]):
            line = f"  {m[1]} = getelementptr i8, ptr {refs[m[2]]}.rom, i32 0"
        out.append(line)
    path.write_text("\n".join(out) + "\n", encoding="utf-8")
