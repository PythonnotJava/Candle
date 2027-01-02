//! Resolve SDK numeric types before erasing them to efficient primitive carriers.
use candle_ast::*;
use candle_modules::ModuleGraph;
use std::collections::HashMap;
#[cfg(test)]
mod tests;
mod walk;

const NAMES: [&str; 12] = [
    "Int8", "Uint8", "Int16", "Uint16", "Int32", "Uint32", "Int64", "Uint64", "Float16",
    "BFloat16", "Float32", "Float64",
];
#[derive(Default)]
pub(super) struct Plan {
    kinds: HashMap<String, u8>,
    names: HashMap<u8, String>,
    carriers: HashMap<String, String>,
    layouts: HashMap<(String, String), String>,
    elements: HashMap<String, u8>,
    ops: String,
}
impl Plan {
    pub fn new(graph: &ModuleGraph, unit: &CompilationUnit, narrow: bool) -> Self {
        let mut p = Self::default();
        let mut classes = HashMap::new();
        for d in &unit.declarations {
            let Declaration::Class(c) = d else { continue };
            let Some(m) = graph
                .modules
                .iter()
                .find(|m| m.source.id() == c.name.span.file)
            else {
                continue;
            };
            let full = &c.name.text;
            let name = full.rsplit('_').next().unwrap_or(full);
            if m.path.ends_with("typed_data/fixed.candle") {
                let k = match name {
                    "IntPtr" => {
                        if narrow {
                            5
                        } else {
                            7
                        }
                    }
                    "UintPtr" => {
                        if narrow {
                            6
                        } else {
                            8
                        }
                    }
                    _ => {
                        if let Some(i) = NAMES.iter().position(|n| *n == name) {
                            i as u8 + 1
                        } else {
                            continue;
                        }
                    }
                };
                p.kinds.insert(full.clone(), k);
                if !name.ends_with("Ptr") {
                    p.names.insert(k, full.clone());
                }
                p.carriers
                    .insert(full.clone(), if k <= 8 { "int" } else { "double" }.into());
            } else if name == "FixedOps"
                && (m.path.ends_with("typed_data/fixed_ops.candle")
                    || m.path.ends_with("typed_data/fixed_ops.web.candle"))
            {
                p.ops = full.clone();
            } else if m.path.ends_with("typed_data/packed.candle")
                || m.path.ends_with("panum/packed.candle")
            {
                classes.insert(name.to_string(), full.clone());
            }
        }
        for (ty, &k) in &p.kinds {
            let n = NAMES[k as usize - 1];
            for (container, layout) in [
                ("List", format!("Packed{n}List")),
                ("Array", format!("{n}Tensor")),
            ] {
                if let Some(target) = classes.get(&layout) {
                    p.layouts
                        .insert((container.into(), ty.clone()), target.clone());
                    p.elements.insert(target.clone(), k);
                }
            }
        }
        p
    }
    pub fn specialize(&self, unit: &CompilationUnit) -> Result<CompilationUnit, String> {
        candle_generics::monomorphize_with(unit, &self.layouts, &self.carriers)
            .map_err(|e| e.message)
    }
    pub fn lift(&self, unit: &CompilationUnit) -> Result<CompilationUnit, String> {
        let span = unit.span;
        let types = self
            .elements
            .iter()
            .map(|(name, k)| {
                (
                    name.clone(),
                    TypeRef {
                        name: Name {
                            text: self.names[k].clone(),
                            span,
                        },
                        arguments: vec![],
                        nullable: false,
                        span,
                    },
                )
            })
            .collect();
        candle_lambda::lift_with_elements(unit, &types)
            .map_err(|e| format!("Lambda lifting failed: {}", e.message))
    }
    pub fn lower(&self, graph: &ModuleGraph, unit: &mut CompilationUnit) -> Result<(), String> {
        walk::run(self, graph, unit)
    }
}
