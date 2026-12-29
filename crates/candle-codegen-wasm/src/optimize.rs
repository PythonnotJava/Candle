//! Whole-module reachability over the merged call graph. Do not retain a
//! host capability (e.g. a WASI clock) just because the SDK supports it.
use std::convert::Infallible;
use wasm_encoder as enc;
use wasm_encoder::reencode::{self, Reencode};
use wasmparser as p;

struct Layout {
    remap: Vec<Option<u32>>,
    imports: usize,
    table_used: bool,
    first: u32,
    release: bool,
}
type R = Result<(), reencode::Error<Infallible>>;
impl Reencode for Layout {
    type Error = Infallible;
    fn function_index(&mut self, n: u32) -> Result<u32, reencode::Error<Infallible>> {
        self.remap[n as usize].ok_or(reencode::Error::InvalidCodeSectionSize)
    }
    fn parse_import_section(
        &mut self,
        s: &mut enc::ImportSection,
        r: p::ImportSectionReader<'_>,
    ) -> R {
        let mut index = 0;
        for x in r {
            let i = x?;
            if matches!(i.ty, p::TypeRef::Func(_)) {
                index += 1;
                if self.remap[index - 1].is_none() {
                    continue;
                }
            }
            self.parse_import(s, i)?;
        }
        Ok(())
    }
    fn parse_function_section(
        &mut self,
        s: &mut enc::FunctionSection,
        r: p::FunctionSectionReader<'_>,
    ) -> R {
        for (n, x) in r.into_iter().enumerate() {
            if self.remap[self.imports + n].is_some() {
                s.function(x?);
            }
        }
        Ok(())
    }
    fn parse_code_section(&mut self, s: &mut enc::CodeSection, r: p::CodeSectionReader<'_>) -> R {
        for (n, x) in r.into_iter().enumerate() {
            if self.remap[self.imports + n].is_none() {
                continue;
            }
            let body = x?;
            if !self.release || self.imports + n < self.first as usize {
                self.parse_function_body(s, body)?;
                continue;
            }
            let mut func = self.new_function_with_parsed_locals(&body)?;
            let mut ops = body.get_operators_reader()?;
            let mut pending = None;
            while !ops.eof() {
                let op = self.parse_instruction(&mut ops)?;
                // A consumed SSA result need not round-trip through the local file.
                if let Some(id) = pending.take() {
                    if matches!(op, enc::Instruction::LocalGet(i) if i==id) {
                        func.instruction(&enc::Instruction::LocalTee(id));
                        continue;
                    }
                    func.instruction(&enc::Instruction::LocalSet(id));
                }
                if let enc::Instruction::LocalSet(id) = op {
                    pending = Some(id)
                } else {
                    func.instruction(&op);
                }
            }
            s.function(&func);
        }
        Ok(())
    }
    fn parse_element_section(
        &mut self,
        s: &mut enc::ElementSection,
        r: p::ElementSectionReader<'_>,
    ) -> R {
        if self.table_used {
            reencode::utils::parse_element_section(self, s, r)?;
        }
        Ok(())
    }
}

fn layout(bytes: &[u8], first: u32, release: bool) -> Result<Layout, p::BinaryReaderError> {
    use p::{Operator as Op, Payload as P};
    let mut work = Vec::new();
    let mut edges = Vec::new();
    let mut elements = vec![];
    let mut indirect = vec![];
    let mut imports = 0;
    let mut table_used = false;
    for part in p::Parser::new(0).parse_all(bytes) {
        match part? {
            P::ImportSection(s) => {
                for x in s {
                    match x?.ty {
                        p::TypeRef::Func(_) => imports += 1,
                        // Worker bootstrapping can invoke table slots from JS.
                        p::TypeRef::Memory(m) if m.shared => table_used = true,
                        _ => {}
                    }
                }
            }
            P::StartSection { func, .. } => work.push(func),
            P::ExportSection(s) => {
                for x in s {
                    let x = x?;
                    if x.kind == p::ExternalKind::Func {
                        work.push(x.index);
                    }
                }
            }
            P::ElementSection(s) => {
                for x in s {
                    if let p::ElementItems::Functions(items) = x?.items {
                        for i in items {
                            elements.push(i?)
                        }
                    }
                }
            }
            P::CodeSectionEntry(body) => {
                let mut body_edges = Vec::new();
                let mut calls_table = false;
                for op in body.get_operators_reader()? {
                    match op? {
                        Op::Call { function_index }
                        | Op::ReturnCall { function_index }
                        | Op::RefFunc { function_index } => body_edges.push(function_index),
                        Op::CallIndirect { .. } | Op::ReturnCallIndirect { .. } => {
                            calls_table = true
                        }
                        _ => {}
                    }
                }
                edges.push(body_edges);
                indirect.push(calls_table);
            }
            _ => {}
        }
    }
    if table_used {
        work.append(&mut elements);
    }
    let mut live = vec![false; imports + edges.len()];
    while let Some(id) = work.pop() {
        let n = id as usize;
        if live[n] {
            continue;
        }
        live[n] = true;
        if n < imports {
            continue;
        }
        if !table_used && indirect[n - imports] {
            table_used = true;
            work.append(&mut elements);
        }
        work.extend_from_slice(&edges[n - imports]);
    }
    let mut next = 0;
    let remap = live
        .into_iter()
        .map(|keep| {
            keep.then(|| {
                next += 1;
                next - 1
            })
        })
        .collect();
    Ok(Layout {
        remap,
        imports,
        table_used,
        first,
        release,
    })
}

pub(super) fn finish(
    bytes: &[u8],
    first: u32,
    names: &[String],
    release: bool,
) -> Result<Vec<u8>, String> {
    let mut l = layout(bytes, first, release).map_err(|e| e.to_string())?;
    let mut out = enc::Module::new();
    l.parse_core_module(&mut out, p::Parser::new(0), bytes)
        .map_err(|e| e.to_string())?;
    if !release {
        let mut section = enc::NameSection::new();
        let mut symbols = enc::NameMap::new();
        for (i, n) in names.iter().enumerate() {
            if let Some(id) = l.remap[first as usize + i] {
                symbols.append(id, n);
            }
        }
        section.functions(&symbols);
        out.section(&section);
    }
    let bytes = out.finish();
    p::Validator::new()
        .validate_all(&bytes)
        .map_err(|e| format!("optimized module validation: {e}"))?;
    Ok(bytes)
}

/// Inline a precisely recognized, side-effect-free Candle helper. Inlining
/// only the matching ordered parameters preserves call-site evaluation order.
pub(super) fn inline_candidates(m: &super::Module) -> std::collections::HashMap<String, super::B> {
    use super::{B, I, T, Term};
    let mut inline = std::collections::HashMap::new();
    for f in &m.functions {
        let [a, b] = f.parameters.as_slice() else {
            continue;
        };
        let [block] = f.blocks.as_slice() else {
            continue;
        };
        let [
            I::Load {
                local: x,
                result: l,
            },
            I::Load {
                local: y,
                result: r,
            },
            I::Binary {
                left,
                right,
                result,
                operator,
            },
        ] = block.instructions.as_slice()
        else {
            continue;
        };
        if a.local == *x
            && b.local == *y
            && a.ty == b.ty
            && matches!(a.ty, T::Double | T::Int | T::Bool | T::Char)
            && l == left
            && r == right
            && matches!(block.terminator,Term::Return(Some(v)) if v==*result)
            && !matches!(
                operator,
                B::Divide | B::Remainder | B::FloorDivide | B::Power
            )
        {
            inline.insert(f.name.clone(), *operator);
        }
    }
    inline
}
