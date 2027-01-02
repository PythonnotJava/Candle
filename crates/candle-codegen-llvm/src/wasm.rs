//! Browser and standalone reactor entry points. The host only sees numeric ABI values.
use super::*;

/// Compile a module for the 32-bit Emscripten data model. Keep the native backend intact.
pub fn emit_wasm_llvm(
    module: &Module,
    name: &str,
    exports: &[String],
) -> Result<String, CodegenError> {
    emit_module(module, name, "internal ", Some(exports), None, Some("wasm32-unknown-emscripten"), false)
}

fn numeric(ty: CirType) -> bool {
    matches!(
        ty,
        CirType::Int | CirType::Double | CirType::Bool | CirType::Char
    )
}

/// All exported entry points initialize statics once, regardless of call order.
pub(super) fn entry_points(
    out: &mut String,
    module: &Module,
    exports: &[String],
) -> Result<(), CodegenError> {
    let main = module
        .functions
        .iter()
        .find(|f| f.name == "main" && !f.is_external);
    if main.is_none() && exports.is_empty() {
        return Err(error("Wasm needs main() or at least one --export function"));
    }
    out.push_str(
        "\ndeclare void @llvm.trap()\n@.cw.initialized = internal global i1 false\n\
        define internal void @.cw.init() {\nentry:\n\
          %ready = load i1, ptr @.cw.initialized\n\
          br i1 %ready, label %done, label %init\ninit:\n\
          store i1 true, ptr @.cw.initialized\n",
    );
    for ty in &module.types {
        writeln!(
            out,
            "  call void @candle_rt_type_register(i32 {}, i32 {}, ptr @.candle.type.{}, i64 {})",
            ty.id,
            ty.parent_id,
            ty.id,
            ty.name.len()
        )
        .unwrap();
    }
    for field in &module.statics {
        if is_gc_reference(field.ty) {
            writeln!(
                out,
                "  call void @candle_rt_gc_add_root(ptr @{})",
                llvm_symbol(&field.name)
            )
            .unwrap();
        }
    }
    for (index, init) in module.static_initializers.iter().enumerate() {
        writeln!(out, "  call void @{}()", llvm_symbol(&init.function)).unwrap();
        writeln!(out, "  %init_error{index} = call i1 @candle_rt_exception_has()\n  br i1 %init_error{index}, label %done, label %next{index}\nnext{index}:").unwrap();
    }
    out.push_str("  br label %done\ndone:\n  ret void\n}\n");
    if let Some(main) = main {
        let asynchronous = module
            .functions
            .iter()
            .any(|f| f.async_resume && f.name == "main__resume");
        if asynchronous {
            out.push_str("declare i32 @cw_main_future(ptr)\n");
        } else if main.return_type != CirType::Int {
            return Err(error(
                "Web entry point requires int main() or Future<int> main() async",
            ));
        }
        out.push_str("define i32 @candle_start() {\nentry:\n  call void @.cw.init()\n  %bad = call i1 @candle_rt_exception_has()\n  br i1 %bad, label %fail, label %start\nstart:\n");
        writeln!(
            out,
            "  %answer = call {} @candle_main()",
            llvm_type(main.return_type)
        )
        .unwrap();
        out.push_str(
            "  %threw = call i1 @candle_rt_exception_has()\n\
           br i1 %threw, label %fail, label %normal\nfail:\n\
           call void @candle_rt_exception_report_unhandled()\n  ret i32 1\nnormal:\n",
        );
        if asynchronous {
            out.push_str("  %exit = call i32 @cw_main_future(ptr %answer)\n");
        } else {
            out.push_str("  %exit = trunc i64 %answer to i32\n");
        }
        out.push_str("  ret i32 %exit\n}\n");
    }
    for (index, name) in exports.iter().enumerate() {
        if name == "main"
            || name.starts_with('_')
            || !name.starts_with(|c: char| c.is_ascii_alphabetic())
            || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            || matches!(
                name.as_str(),
                "memory"
                    | "candle_start"
                    | "stackSave"
                    | "stackRestore"
                    | "stackAlloc"
                    | "malloc"
                    | "free"
            )
        {
            return Err(error(format!(
                "invalid or reserved Wasm export name '{name}'"
            )));
        }
        let f = module
            .functions
            .iter()
            .find(|f| f.name == *name && !f.is_external)
            .ok_or_else(|| error(format!("unknown Candle function for --export: {name}")))?;
        if !(numeric(f.return_type) || f.return_type == CirType::Void)
            || f.parameters.iter().any(|p| !numeric(p.ty))
        {
            return Err(error(format!(
                "Wasm export '{name}' requires int, double, bool or char parameters and a numeric or void result"
            )));
        }
        let args = f
            .parameters
            .iter()
            .enumerate()
            .map(|(n, p)| format!("{} %a{n}", llvm_type(p.ty)))
            .collect::<Vec<_>>()
            .join(", ");
        let ret = llvm_type(f.return_type);
        let (assignment, value) = if f.return_type == CirType::Void {
            ("", "")
        } else {
            ("%r = ", " %r")
        };
        writeln!(out, "define {ret} @__cw_export_{index}({args}) \"wasm-export-name\"=\"{name}\" {{\nentry:\n  call void @.cw.init()\n  %bad = call i1 @candle_rt_exception_has()\n  br i1 %bad, label %fail, label %start\nstart:").unwrap();
        writeln!(
            out,
            "  {assignment}call {ret} @{}({args})",
            llvm_symbol(name)
        )
        .unwrap();
        out.push_str("  %threw = call i1 @candle_rt_exception_has()\n  br i1 %threw, label %fail, label %ok\nfail:\n  call ptr @candle_rt_exception_take()\n  call void @llvm.trap()\n  unreachable\nok:\n");
        writeln!(out, "  ret {ret}{value}\n}}").unwrap();
    }
    Ok(())
}
