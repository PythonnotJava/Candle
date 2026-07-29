use std::fmt::Write;

use crate::Module;

pub fn format_module(module: &Module) -> String {
    let mut output = String::new();
    for function in &module.functions {
        let _ = write!(output, "func @{}(", function.name);
        for (index, parameter) in function.parameters.iter().enumerate() {
            if index > 0 {
                output.push_str(", ");
            }
            let _ = write!(output, "%{}: {:?}", parameter.name, parameter.ty);
        }
        let _ = writeln!(output, ") -> {:?} {{", function.return_type);
        for block in &function.blocks {
            let _ = writeln!(output, "bb{}:", block.id);
            for instruction in &block.instructions {
                let _ = writeln!(output, "    {instruction:?}");
            }
            let _ = writeln!(output, "    {:?}", block.terminator);
        }
        output.push_str("}\n\n");
    }
    output
}
