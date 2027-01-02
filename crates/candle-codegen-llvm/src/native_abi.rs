//! Preserve the host C calling convention without changing Candle's internal
//! invoke and closure ABIs. LLVM inlines each bridge at the call site.
use super::{llvm_symbol, llvm_type, native_function_name};
use candle_cir::{CirType, Function};
use std::fmt::Write;

pub(super) fn symbol(f: &Function) -> String {
    if f.native_abi.is_empty() {
        llvm_symbol(native_function_name(&f.name))
    } else {
        llvm_symbol(&format!(".candle.abi.{}", f.name))
    }
}
fn native(id: u8, ty: CirType) -> &'static str {
    match id {
        1 | 2 => "i8",
        3 | 4 => "i16",
        5 | 6 => "i32",
        11 => "float",
        _ => llvm_type(ty),
    }
}
// On x86-64 SysV, small C integer parameters and results are extended.
fn ext(id: u8) -> &'static str {
    if cfg!(all(target_arch = "x86_64", not(windows))) {
        match id {
            1 | 3 => "signext ",
            2 | 4 => "zeroext ",
            _ => "",
        }
    } else {
        ""
    }
}
pub(super) fn emit(out: &mut String, f: &Function) {
    let result = f.native_abi[0];
    let nret = native(result, f.return_type);
    let ret = llvm_type(f.return_type);
    let target = llvm_symbol(native_function_name(&f.name));
    let mut args = Vec::new();
    let mut params = Vec::new();
    let mut declarations = Vec::new();
    let mut body = String::new();
    for (i, p) in f.parameters.iter().enumerate() {
        let id = f.native_abi[i + 1];
        let ty = llvm_type(p.ty);
        let raw = native(id, p.ty);
        let attr = ext(id);
        params.push(format!("{ty} %x{i}"));
        declarations.push(format!("{raw} {attr}").trim_end().to_string());
        let value = if ty == raw {
            format!("%x{i}")
        } else {
            let op = if id == 11 { "fptrunc" } else { "trunc" };
            writeln!(body, "  %c{i} = {op} {ty} %x{i} to {raw}").unwrap();
            format!("%c{i}")
        };
        args.push(format!("{raw} {attr}{value}"));
    }
    writeln!(
        out,
        "declare {}{nret} @{target}({})",
        ext(result),
        declarations.join(", ")
    )
    .unwrap();
    writeln!(
        out,
        "define internal {ret} @{}({}) alwaysinline {{",
        symbol(f),
        params.join(", ")
    )
    .unwrap();
    out.push_str(&body);
    let bind = if ret == "void" { "" } else { "%r = " };
    writeln!(
        out,
        "  {bind}call {}{nret} @{target}({})",
        ext(result),
        args.join(", ")
    )
    .unwrap();
    if ret == "void" {
        out.push_str("  ret void\n");
    } else if nret == ret {
        writeln!(out, "  ret {ret} %r").unwrap();
    } else {
        let op = match result {
            11 => "fpext",
            1 | 3 | 5 => "sext",
            _ => "zext",
        };
        writeln!(out, "  %v = {op} {nret} %r to {ret}\n  ret {ret} %v").unwrap();
    }
    out.push_str("}\n");
}
