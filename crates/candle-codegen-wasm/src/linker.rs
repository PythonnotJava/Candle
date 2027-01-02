//! Append Candle functions and immutable literal bytes to an SDK runtime image.
//! Preserve its function indexes until all closure-table slots have been bound.
use super::*;
use std::borrow::Cow;
use wasm_encoder as enc;
use wasm_encoder::reencode::{self, Reencode};
use wasmparser as p;

type R = Result<(), reencode::Error<std::convert::Infallible>>;

pub(super) struct Link {
    pub target: Target,
    pub sp: u32,
    pub inline: HashMap<String, B>,
    pub fixed: HashMap<String, fixed::Method>,
    unused_partitions: Vec<u32>,
    pub scalar: bool,
    pub base: u32,
    pub statics: HashMap<String, u32>,
    pub bodies: Vec<enc::Function>,
    pub exports: Vec<(String, u32)>,
    pub names: Vec<String>,
    pub returns_value: HashSet<String>,
    ids: HashMap<String, u32>,
    first: u32,
    original_imports: u32,
    host: Vec<(String, u32)>,
    table_base: u32,
    table: Vec<u32>,
    slots: HashMap<u32, u32>,
    type_base: u32,
    types: Vec<(Vec<V>, Option<V>)>,
    declarations: Vec<u32>,
    bytes: Vec<u8>,
    strings: HashMap<Vec<u8>, u32>,
    image: &'static [u8],
}

impl Link {
    pub fn new(target: Target) -> Result<Self, String> {
        let image: &[u8] = match target {
            Target::Standalone => include_bytes!("../../../runtime/web/images/standalone.wasm"),
            Target::Browser => include_bytes!("../../../runtime/web/images/main.wasm"),
            Target::Shared => include_bytes!("../../../runtime/web/images/main.mt.wasm"),
        };
        let (mut first, mut type_base, mut table_base) = (0, 0, 0);
        let mut ids = HashMap::new();
        let mut original_imports = 0;
        let mut globals = vec![];
        let (mut sp, mut storage) = (None, None);
        for part in p::Parser::new(0).parse_all(image) {
            match part.map_err(|e| e.to_string())? {
                p::Payload::TypeSection(s) => type_base = s.count(),
                p::Payload::FunctionSection(s) => first += s.count(),
                p::Payload::ImportSection(s) => {
                    for item in s {
                        match item.map_err(|e| e.to_string())?.ty {
                            p::TypeRef::Func(_) => {
                                first += 1;
                                original_imports += 1;
                            }
                            p::TypeRef::Global(_) => globals.push(0),
                            _ => {}
                        }
                    }
                }
                p::Payload::GlobalSection(s) => {
                    for item in s {
                        let g = item.map_err(|e| e.to_string())?;
                        globals.push(
                            match g
                                .init_expr
                                .get_operators_reader()
                                .read()
                                .map_err(|e| e.to_string())?
                            {
                                p::Operator::I32Const { value } => value as u32,
                                _ => 0,
                            },
                        );
                    }
                }
                p::Payload::ExportSection(s) => {
                    for item in s {
                        let x = item.map_err(|e| e.to_string())?;
                        if x.kind == p::ExternalKind::Func {
                            ids.insert(x.name.to_owned(), x.index);
                        }
                        if x.name == "__stack_pointer" {
                            sp = Some(x.index);
                        }
                        if x.name == "cw_static_memory" {
                            storage = globals.get(x.index as usize).copied();
                        }
                    }
                }
                p::Payload::TableSection(s) => {
                    for item in s {
                        table_base = item.map_err(|e| e.to_string())?.ty.initial as u32;
                    }
                }
                _ => {}
            }
        }
        Ok(Self {
            scalar: false,
            inline: HashMap::new(),
            fixed: HashMap::new(),
            unused_partitions: Vec::new(),
            returns_value: HashSet::new(),
            target,
            first,
            original_imports,
            host: vec![],
            type_base,
            table_base,
            ids,
            sp: sp.ok_or("missing stack pointer")?,
            base: storage
                .filter(|i| *i > 0)
                .ok_or("missing runtime data space")?,
            image,
            bytes: vec![0; 8],
            statics: HashMap::new(),
            table: vec![],
            slots: HashMap::new(),
            bodies: vec![],
            exports: vec![],
            names: vec![],
            declarations: vec![],
            types: vec![],
            strings: HashMap::new(),
        })
    }
    /// Imports are inserted between existing imports and runtime definitions.
    /// Address references generated by Candle already use the shifted indices.
    pub fn bind_host(&mut self, imports: &[&Function]) -> Result<(), String> {
        if imports.is_empty() {
            return Ok(());
        }
        if self.target == Target::Standalone {
            return Err("browser package in a standalone module".into());
        }
        let n = imports.len() as u32;
        for index in self.ids.values_mut() {
            if *index >= self.original_imports {
                *index += n;
            }
        }
        self.first += n;
        for f in imports {
            let index = self.original_imports + self.host.len() as u32;
            if self.ids.insert(f.name.clone(), index).is_some() {
                return Err(format!("conflicting host symbol {}", f.name));
            }
            let sig = self.sig(&params(f), result(f.return_type));
            self.host.push((f.name.clone(), sig));
        }
        Ok(())
    }
    pub fn sig(&mut self, params: &[V], res: Option<V>) -> u32 {
        if let Some(n) = self
            .types
            .iter()
            .position(|(p, t)| p == params && *t == res)
        {
            return self.type_base + n as u32;
        }
        self.types.push((params.to_vec(), res));
        self.type_base + self.types.len() as u32 - 1
    }
    pub fn declare(&mut self, name: &str, params: &[V], res: Option<V>) -> Result<u32, String> {
        let id = self.first + self.declarations.len() as u32;
        if self.ids.insert(name.to_owned(), id).is_some() {
            return Err(format!("conflicting Wasm symbol {name}"));
        }
        let ty = self.sig(params, res);
        self.declarations.push(ty);
        self.names.push(name.into());
        Ok(id)
    }
    pub fn id(&self, name: &str) -> Result<u32, String> {
        self.ids.get(name).copied().ok_or_else(||format!("no {:?} binding for '{name}'. Use import web for browser APIs or --target native for OS functions",self.target))
    }
    pub fn table_slot(&mut self, name: &str) -> Result<u32, String> {
        let id = self.id(name)?;
        Ok(*self.slots.entry(id).or_insert_with(|| {
            let slot = self.table_base + self.table.len() as u32;
            self.table.push(id);
            slot
        }))
    }
    /// The runtime function table is also used by JS workers. Preserve its
    /// slot numbers but omit the bodies of private matrix callbacks when
    /// their only possible callers are absent from the application's graph.
    pub fn select_partitions(&mut self, live: &HashSet<String>) {
        for (owner, callback) in [
            ("td_matmul", "cw_matrix_partition"),
            ("td_transpose", "cw_transpose_partition"),
        ] {
            if !live.contains(owner) && !live.contains(callback) {
                if let Some(id) = self.ids.get(callback) {
                    self.unused_partitions.push(*id);
                }
            }
        }
    }

    pub fn literal(&mut self, data: &[u8]) -> u32 {
        if let Some(&addr) = self.strings.get(data) {
            return addr;
        }
        let addr = self.base + self.bytes.len() as u32;
        self.bytes.extend_from_slice(data);
        self.bytes.push(0);
        self.strings.insert(data.to_vec(), addr);
        addr
    }
    pub fn static_field(&mut self, name: &str) {
        self.statics
            .insert(name.to_string(), self.base + self.bytes.len() as u32);
        self.bytes.extend_from_slice(&[0; 8]);
    }
    pub fn finish(mut self, release: bool) -> Result<Vec<u8>, String> {
        if self.bytes.len() > 2 * 1024 * 1024 {
            return Err("Wasm globals and literals exceed the 2 MiB image reservation".into());
        }
        if self.bodies.len() != self.declarations.len() {
            return Err("Wasm declaration/body mismatch".into());
        }
        let mut out = enc::Module::new();
        let original = self.image;
        self.parse_core_module(&mut out, p::Parser::new(0), original)
            .map_err(|e| e.to_string())?;
        let bytes = out.finish();
        if let Err(e) = p::Validator::new().validate_all(&bytes) {
            let mut id = 0;
            for part in p::Parser::new(0).parse_all(&bytes).flatten() {
                match part {
                    p::Payload::ImportSection(s) => {
                        id += s
                            .into_iter()
                            .flatten()
                            .filter(|i| matches!(i.ty, p::TypeRef::Func(_)))
                            .count() as u32
                    }
                    p::Payload::CodeSectionEntry(f) => {
                        if f.range().contains(&e.offset()) && id >= self.first {
                            let name = &self.names[(id - self.first) as usize];
                            let ops = f
                                .get_operators_reader()
                                .unwrap()
                                .into_iter_with_offsets()
                                .flatten()
                                .filter(|(_, pos)| pos.abs_diff(e.offset()) < 22)
                                .collect::<Vec<_>>();
                            return Err(format!("invalid Wasm in {name}: {e}; near {ops:?}"));
                        }
                        id += 1
                    }
                    _ => {}
                }
            }
            return Err(format!("Wasm link error: {e}"));
        }
        optimize::finish(&bytes, self.first, &self.names, release)
    }
}

impl Reencode for Link {
    type Error = std::convert::Infallible;
    fn function_index(&mut self, index: u32) -> Result<u32, reencode::Error<Self::Error>> {
        Ok(if index < self.original_imports {
            index
        } else {
            index + self.host.len() as u32
        })
    }

    fn parse_import_section(
        &mut self,
        s: &mut enc::ImportSection,
        r: p::ImportSectionReader<'_>,
    ) -> R {
        reencode::utils::parse_import_section(self, s, r)?;
        for (name, sig) in &self.host {
            s.import("env", name, enc::EntityType::Function(*sig));
        }
        Ok(())
    }
    fn parse_custom_section(&mut self, _: &mut enc::Module, _: p::CustomSectionReader<'_>) -> R {
        Ok(())
    }
    fn parse_type_section(&mut self, s: &mut enc::TypeSection, r: p::TypeSectionReader<'_>) -> R {
        reencode::utils::parse_type_section(self, s, r)?;
        for (p, t) in &self.types {
            s.ty().function(p.iter().copied(), t.iter().copied());
        }
        Ok(())
    }
    fn parse_function_section(
        &mut self,
        s: &mut enc::FunctionSection,
        r: p::FunctionSectionReader<'_>,
    ) -> R {
        reencode::utils::parse_function_section(self, s, r)?;
        for &i in &self.declarations {
            s.function(i);
        }
        Ok(())
    }
    fn parse_code_section(&mut self, s: &mut enc::CodeSection, r: p::CodeSectionReader<'_>) -> R {
        let base = self.original_imports + self.host.len() as u32;
        for (i, body) in r.into_iter().enumerate() {
            let body = body?;
            if self.unused_partitions.contains(&(base + i as u32)) {
                let mut stub = enc::Function::new([]);
                stub.instruction(&enc::Instruction::Unreachable);
                stub.instruction(&enc::Instruction::End);
                s.function(&stub);
            } else {
                self.parse_function_body(s, body)?;
            }
        }
        for f in &self.bodies {
            s.function(f);
        }
        Ok(())
    }
    fn parse_table_section(
        &mut self,
        s: &mut enc::TableSection,
        r: p::TableSectionReader<'_>,
    ) -> R {
        for table in r {
            let mut ty = self.table_type(table?.ty)?;
            ty.minimum += self.table.len() as u64;
            if let Some(limit) = ty.maximum.as_mut() {
                *limit = (*limit).max(ty.minimum);
            }
            s.table(ty);
        }
        Ok(())
    }
    fn parse_element_section(
        &mut self,
        s: &mut enc::ElementSection,
        r: p::ElementSectionReader<'_>,
    ) -> R {
        reencode::utils::parse_element_section(self, s, r)?;
        if !self.table.is_empty() {
            s.active(
                None,
                &enc::ConstExpr::i32_const(self.table_base as i32),
                enc::Elements::Functions(Cow::Borrowed(&self.table)),
            );
        }
        Ok(())
    }
    fn parse_data_section(&mut self, s: &mut enc::DataSection, r: p::DataSectionReader<'_>) -> R {
        reencode::utils::parse_data_section(self, s, r)?;
        s.active(
            0,
            &enc::ConstExpr::i32_const(self.base as i32),
            self.bytes.iter().copied(),
        );
        Ok(())
    }
    fn data_count(&mut self, n: u32) -> Result<u32, reencode::Error<Self::Error>> {
        Ok(n + 1)
    }
    fn parse_export_section(
        &mut self,
        s: &mut enc::ExportSection,
        r: p::ExportSectionReader<'_>,
    ) -> R {
        for item in r {
            let x = item?;
            // Hide internal ABI and data addresses. JavaScript needs only
            // external callback entry points and Emscripten bootstrap helpers.
            if x.name.starts_with("candle_ext_")
                || x.name.starts_with("candle_rt_")
                || x.name.starts_with("candle_array_")
                || x.name.starts_with("td_")
                || x.name == "__stack_pointer"
                || x.name.starts_with("cw_") && x.name != "cw_json_bytes"
                || x.name.starts_with("cweb_")
                    && !matches!(
                        x.name,
                        "cweb_dispatch"
                            | "cweb_string_buffer"
                            | "cweb_browser_error"
                            | "cweb_release_callback"
                    )
                    && !x.name.starts_with("cweb_settle")
                    && !x.name.starts_with("cweb_resolve")
                    && !x.name.starts_with("cweb_on_")
            {
                continue;
            }
            self.parse_export(s, x)?;
        }
        for (n, id) in &self.exports {
            s.export(n, enc::ExportKind::Func, *id);
        }
        Ok(())
    }
}

/// No C, startup data, stack pointer or imports are needed by arithmetic-only
/// libraries. Admit only CIR operations proven independent of the runtime.
impl Link {
    pub fn scalars(
        &mut self,
        m: &Module,
        live: &HashSet<String>,
        public: &[&Function],
        release: bool,
    ) -> Result<Option<Vec<u8>>, String> {
        let defs: Vec<_> = m
            .functions
            .iter()
            .filter(|f| live.contains(&f.name))
            .collect();
        for f in &defs {
            if public
                .iter()
                .any(|p| p.name == f.name && p.parameters.iter().any(|a| is_ref(a.ty)))
                || f.is_external
                || f.async_resume
                || f.generator_resume
                || f.generator_close
                || f.value_types.iter().any(|t| is_ref(*t))
                || f.locals.iter().any(|l| is_ref(l.ty))
            {
                return Ok(None);
            }
            for i in f.blocks.iter().flat_map(|b| &b.instructions) {
                let ok = match i {
                    I::ConstInt { .. }
                    | I::ConstDouble { .. }
                    | I::ConstChar { .. }
                    | I::ConstBool { .. }
                    | I::Load { .. }
                    | I::Store { .. }
                    | I::IntToDouble { .. }
                    | I::IntToChar { .. }
                    | I::CharToInt { .. }
                    | I::Phi { .. }
                    | I::Unary { .. }
                    | I::ExceptionHas { .. } => true,
                    I::Binary { operator, left, .. } => match operator {
                        B::FloorDivide | B::Power | B::Remainder => false,
                        B::Divide => f.value_types[*left as usize] == T::Double,
                        _ => true,
                    },
                    I::Call { function, .. } => {
                        live.contains(function)
                            || matches!(
                                function.as_str(),
                                "mathFloor" | "mathCeil" | "mathSqrt" | "mathAbs"
                            )
                    }
                    _ => false,
                };
                if !ok {
                    return Ok(None);
                }
            }
        }
        self.scalar = true;
        self.type_base = 0;
        self.first = 0;
        self.ids.clear();
        for f in &defs {
            self.declare(&f.name, &params(f), result(f.return_type))?;
        }
        let init = self.declare("#initialize", &[], None)?;
        let mut out = enc::Module::new();
        let mut ts = enc::TypeSection::new();
        let mut fs = enc::FunctionSection::new();
        let mut exp = enc::ExportSection::new();
        let mut code = enc::CodeSection::new();
        for f in defs {
            code.function(&Emitter::new(f, self).finish()?);
        }
        let mut noop = enc::Function::new([]);
        noop.instruction(&W::End);
        code.function(&noop);
        for (p, t) in &self.types {
            ts.ty().function(p.iter().copied(), t.iter().copied());
        }
        for &ty in &self.declarations {
            fs.function(ty);
        }
        // Retain the same reactor ABI as the runtime-backed case.
        let mut ms = enc::MemorySection::new();
        ms.memory(enc::MemoryType {
            minimum: 1,
            maximum: Some(1),
            memory64: false,
            shared: false,
            page_size_log2: None,
        });
        exp.export("memory", enc::ExportKind::Memory, 0);
        exp.export("_initialize", enc::ExportKind::Func, init);
        for f in public {
            exp.export(&f.name, enc::ExportKind::Func, self.id(&f.name)?);
        }
        out.section(&ts)
            .section(&fs)
            .section(&ms)
            .section(&exp)
            .section(&code);
        Ok(Some(optimize::finish(
            &out.finish(),
            0,
            &self.names,
            release,
        )?))
    }
}
