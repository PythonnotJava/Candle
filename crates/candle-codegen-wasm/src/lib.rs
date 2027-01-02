//! Candle's direct CIR backend. All Candle instructions, continuations and
//! exports are emitted here. No LLVM invocation, external linker or JS compiler.
use candle_ast::{BinaryOperator as B, UnaryOperator as U};
use candle_cir::{CirType as T, Function, Instruction as I, Module, Terminator as Term, ValueId};
use linker::Link;
use std::collections::{HashMap, HashSet};
use wasm_encoder::{BlockType, Encode, Instruction as W, MemArg, ValType as V};

mod browser;
#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
mod preview;
#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
pub use preview::preview;
pub use browser::browser_script;
mod fixed;
mod flow;
mod linker;
mod op;
mod optimize;
mod runtime;
#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Standalone,
    Browser,
    Shared,
}

fn val(t: T) -> V {
    match t {
        T::Int => V::I64,
        T::Double => V::F64,
        _ => V::I32,
    }
}
fn result(t: T) -> Option<V> {
    (t != T::Void).then(|| val(t))
}
fn is_ref(t: T) -> bool {
    matches!(
        t,
        T::Object(_) | T::Function | T::String | T::Ptr | T::Nullable(_)
    )
}
fn mem(offset: u32) -> MemArg {
    MemArg {
        offset: offset as u64,
        align: 2,
        memory_index: 0,
    }
}

/// Only reach definitions whose addresses or bodies are observable. The Candle
/// prelude includes native declarations even in programs with no host services.
pub fn reachable(module: &Module, exports: &[String]) -> HashSet<String> {
    reachable_from(module, exports, true)
}

fn reachable_from(module: &Module, exports: &[String], page: bool) -> HashSet<String> {
    let defs: HashMap<_, _> = module
        .functions
        .iter()
        .map(|f| (f.name.as_str(), f))
        .collect();
    let mut work = Vec::new();
    if page {
        work.push("main");
    }
    work.extend(
        module
            .static_initializers
            .iter()
            .map(|s| s.function.as_str()),
    );
    work.extend(exports.iter().map(String::as_str));
    let mut used = HashSet::new();
    while let Some(n) = work.pop() {
        let Some(f) = defs.get(n) else { continue };
        if !used.insert(n.to_owned()) {
            continue;
        }
        for i in f.blocks.iter().flat_map(|b| &b.instructions) {
            match i {
                I::Call { function, .. }
                | I::ConstFunction { function, .. }
                | I::ClosureNew { function, .. } => work.push(function),
                I::ParallelForRun { function, .. } => work.push(function),
                I::ParallelRun { tasks, .. } => {
                    work.extend(tasks.iter().map(|t| t.function.as_str()))
                }
                I::AsyncFutureNew {
                    resume_function, ..
                } => work.push(resume_function),
                I::GeneratorNew {
                    resume_function,
                    close_function,
                    ..
                }
                | I::StreamNew {
                    resume_function,
                    close_function,
                    ..
                } => {
                    work.push(resume_function);
                    work.push(close_function);
                }
                I::VirtualCall { candidates, .. } => {
                    work.extend(candidates.iter().map(|(_, n)| n.as_str()))
                }
                _ => {}
            }
        }
    }
    used
}

pub fn uses_compute(module: &Module, exports: &[String]) -> bool {
    let live = reachable(module, exports);
    live.contains("cweb_compute") || live.contains("cweb_submit")
}

pub fn uses_web_devices(module: &Module, exports: &[String]) -> bool {
    let live = reachable(module, exports);
    [
        "cweb_supports",
        "cweb_request",
        "cweb_action",
        "cweb_device_read",
        "cweb_device_name",
    ]
    .iter()
    .any(|name| live.contains(*name))
}

pub fn uses_workers(module: &Module, exports: &[String]) -> bool {
    needs_pool(module, &reachable(module, exports))
}

/// A dedicated computation starts only its entry point and static initializers.
/// It can skip a second pthread pool if no code reachable from it uses one.
pub fn worker_uses_threads(module: &Module, entry: &String) -> bool {
    needs_pool(
        module,
        &reachable_from(module, std::slice::from_ref(entry), false),
    )
}

fn needs_pool(module: &Module, live: &HashSet<String>) -> bool {
    module
        .functions
        .iter()
        .filter(|f| live.contains(&f.name))
        .any(|f| {
            f.name.starts_with("Parallel__")
                || (f.is_external && matches!(f.name.as_str(), "td_matmul" | "td_transpose"))
                || f.name.starts_with("candle_rt_parallel_")
                || f.blocks
                    .iter()
                    .flat_map(|b| &b.instructions)
                    .any(|i| match i {
                        I::ParallelRun { .. }
                        | I::ParallelForRun { .. }
                        | I::ArrayParallelMap { .. }
                        | I::ArrayParallelReduce { .. }
                        | I::ArrayFastMatmul { .. }
                        | I::ArrayMatmul { .. } => true,
                        I::StdCall { symbol, .. } => symbol.starts_with("candle_rt_parallel_"),
                        _ => false,
                    })
        })
}

struct Emitter<'a> {
    f: &'a Function,
    link: &'a mut Link,
    code: Vec<u8>,
    locals: Vec<V>,
    local_base: u32,
    value_base: u32,
    roots: Vec<Option<u32>>,
    root_count: u32,
    frame: u32,
    saved_sp: u32,
    stack: bool,
    scratch_size: u32,
    pc: u32,
    poll: u32,
}
impl<'a> Emitter<'a> {
    fn new(f: &'a Function, link: &'a mut Link) -> Self {
        let local_base = f.parameters.len() as u32;
        let value_base = local_base + f.locals.len() as u32;
        let mut locals = Vec::new();
        let mut root_count = 0;
        let mut roots = Vec::new();
        for ty in f
            .locals
            .iter()
            .map(|l| l.ty)
            .chain(f.value_types.iter().copied())
        {
            locals.push(val(ty));
            roots.push(if is_ref(ty) {
                root_count += 1;
                Some((root_count - 1) * 4)
            } else {
                None
            });
        }
        let mut e = Self {
            f,
            link,
            code: vec![],
            locals,
            local_base,
            value_base,
            roots,
            root_count,
            frame: 0,
            saved_sp: 0,
            stack: root_count > 0
                || f.blocks
                    .iter()
                    .flat_map(|b| &b.instructions)
                    .any(|i| matches!(i, I::ParallelRun { .. } | I::ParallelForRun { .. })),
            scratch_size: 0,
            pc: 0,
            poll: 0,
        };
        e.frame = e.temp(V::I32);
        e.saved_sp = e.temp(V::I32);
        e.pc = e.temp(V::I32);
        e.poll = e.temp(V::I32);
        e
    }
    fn temp(&mut self, v: V) -> u32 {
        let i = self.local_base + self.locals.len() as u32;
        self.locals.push(v);
        i
    }
    fn op(&mut self, i: W<'_>) {
        i.encode(&mut self.code);
    }
    fn i32(&mut self, v: i32) {
        self.op(W::I32Const(v))
    }
    fn i64(&mut self, v: i64) {
        self.op(W::I64Const(v))
    }
    fn ty(&self, v: u32) -> T {
        self.f.value_types[v as usize]
    }
    fn get(&mut self, v: u32) {
        self.op(W::LocalGet(self.value_base + v))
    }
    fn set(&mut self, v: u32) {
        self.assign(self.value_base + v)
    }
    fn load_local(&mut self, l: u32) {
        self.op(W::LocalGet(self.local_base + l))
    }
    fn store_local(&mut self, l: u32) {
        self.assign(self.local_base + l)
    }
    fn assign(&mut self, index: u32) {
        self.op(W::LocalSet(index));
        if let Some(off) = self.roots[(index - self.local_base) as usize] {
            self.op(W::LocalGet(self.frame));
            self.op(W::LocalGet(index));
            self.op(W::I32Store(mem(off)));
        }
    }
    fn as_slot(&mut self, t: T) {
        match val(t) {
            V::F64 => self.op(W::I64ReinterpretF64),
            V::I32 => self.op(W::I64ExtendI32U),
            _ => {}
        }
    }
    fn slot(&mut self, v: ValueId) {
        self.get(v);
        self.as_slot(self.ty(v))
    }
    fn from_slot(&mut self, t: T) {
        match val(t) {
            V::F64 => self.op(W::F64ReinterpretI64),
            V::I32 => self.op(W::I32WrapI64),
            _ => {}
        }
    }
    fn bytes(&mut self, b: &[u8]) -> u32 {
        self.link.literal(b)
    }
    fn sig(&mut self, args: &[V], ret: Option<V>) -> u32 {
        self.link.sig(args, ret)
    }
    fn call(&mut self, name: &str) -> Result<(), String> {
        let id = self.link.id(name)?;
        self.op(W::Call(id));
        Ok(())
    }
    fn ptr(&mut self, name: &str) -> Result<(), String> {
        let id = self.link.table_slot(name)?;
        self.i32(id as i32);
        Ok(())
    }
    fn reserve(&mut self, n: u32) {
        self.scratch_size = self.scratch_size.max(n)
    }
    fn scratch(&mut self, offset: u32) {
        self.reserve(offset + 8);
        self.op(W::LocalGet(self.frame));
        self.i32((((self.root_count * 4 + 7) & !7) + offset) as i32);
        self.op(W::I32Add);
    }
    fn zero(&mut self, t: T) {
        match t {
            T::Void => {}
            T::Double => self.op(W::F64Const(0.0.into())),
            T::Int => self.i64(0),
            _ => self.i32(0),
        }
    }
    fn end_frame(&mut self) -> Result<(), String> {
        if self.root_count != 0 {
            self.op(W::LocalGet(self.frame));
            self.i32(self.root_count as i32);
            self.call("cw_roots_leave")?;
        }
        // Restoring the incoming stack pointer also unwinds reusable scratch.
        if self.stack {
            self.op(W::LocalGet(self.saved_sp));
            self.op(W::GlobalSet(self.link.sp));
        }
        self.op(W::Return);
        Ok(())
    }
}

fn exportable(t: T) -> bool {
    matches!(t, T::Int | T::Double | T::Bool | T::Char | T::String)
}
fn params(f: &Function) -> Vec<V> {
    f.parameters.iter().map(|p| val(p.ty)).collect()
}
fn validate_export<'a>(m: &'a Module, name: &str) -> Result<&'a Function, String> {
    if !name.starts_with(|c: char| c.is_ascii_alphabetic())
        || !name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
        || matches!(
            name,
            "main"
                | "candle_start"
                | "memory"
                | "malloc"
                | "free"
                | "stackSave"
                | "stackRestore"
                | "stackAlloc"
        )
        || name.starts_with("candle_string_")
    {
        return Err(format!("invalid or reserved Wasm export name '{name}'"));
    }
    let f = m
        .functions
        .iter()
        .find(|f| f.name == name && !f.is_external)
        .ok_or_else(|| format!("unknown Candle function for --export: {name}"))?;
    if !(exportable(f.return_type) || f.return_type == T::Void)
        || !f.parameters.iter().all(|p| exportable(p.ty))
    {
        return Err(format!(
            "Wasm export '{name}' supports int, double, bool, char and String, plus void results"
        ));
    }
    Ok(f)
}

/// Code is emitted in a stable module order. Indirect callbacks use indices in
/// the runtime's funcref table, never linear-memory addresses.
pub fn compile(
    m: &Module,
    exports: &[String],
    target: Target,
    release: bool,
) -> Result<Vec<u8>, String> {
    compile_with_host(m, exports, target, release, &[])
}

/// Browser packages can supply explicitly declared, typed JS imports.
pub fn compile_with_host(
    m: &Module,
    exports: &[String],
    target: Target,
    release: bool,
    host: &[&Function],
) -> Result<Vec<u8>, String> {
    let public = exports
        .iter()
        .map(|n| validate_export(m, n))
        .collect::<Result<Vec<_>, _>>()?;
    let live = reachable(m, exports);
    let mut link = Link::new(target)?;
    link.bind_host(host)?;
    link.select_partitions(&live);
    if !host.is_empty() {
        for (name, source) in [
            ("candle_host_pin", "cw_retain"),
            ("candle_host_release", "cw_release"),
            ("candle_host_collect", "candle_rt_gc_collect"),
            ("candle_host_live", "candle_rt_gc_live_objects"),
        ] {
            link.exports.push((name.into(), link.id(source)?));
        }
    }
    link.returns_value.extend(
        m.functions
            .iter()
            .filter(|f| f.return_type != T::Void)
            .map(|f| f.name.clone()),
    );
    if release {
        link.inline = optimize::inline_candidates(m);
        link.fixed = fixed::candidates(m);
    }
    if target == Target::Standalone && !live.contains("main") {
        // The prelude defines log levels and dtype constants. An export-only
        // module with no static loads cannot observe their literal stores.
        let mut simple = live.clone();
        for init in &m.static_initializers {
            if let Some(f) = m.functions.iter().find(|f| f.name == init.function) {
                if let [b] = f.blocks.as_slice() {
                    if matches!(b.terminator, Term::Return(None))
                        && matches!(b.instructions.as_slice(),
                      [I::ConstInt{result,..}|I::ConstDouble{result,..}|I::ConstChar{result,..}|I::ConstBool{result,..},
                       I::StaticStore{name,value}] if value==result && name==&init.name)
                    {
                        simple.remove(&init.function);
                    }
                }
            }
        }
        if m.static_initializers
            .iter()
            .all(|s| !simple.contains(&s.function))
        {
            if let Some(bytes) = link.scalars(m, &simple, &public, release)? {
                return Ok(bytes);
            }
        }
    }
    for field in &m.statics {
        link.static_field(&field.name);
    }
    let defs: Vec<_> = m
        .functions
        .iter()
        .filter(|f| live.contains(&f.name) && !f.is_external)
        .collect();
    let mut adapters = std::collections::BTreeSet::new();
    for f in &defs {
        link.declare(&f.name, &params(f), result(f.return_type))?;
        for i in f.blocks.iter().flat_map(|b| &b.instructions) {
            if let I::ConstFunction { function, .. } = i {
                adapters.insert(function);
            }
        }
    }
    let mut thunks = vec![];
    for name in adapters {
        let f = m
            .functions
            .iter()
            .find(|f| f.name == *name)
            .ok_or_else(|| format!("unknown closure {name}"))?;
        let mut args = vec![V::I32];
        args.extend(params(f));
        link.declare(&format!("#fn:{name}"), &args, result(f.return_type))?;
        let mut body = wasm_encoder::Function::new([]);
        for n in 1..args.len() {
            body.instruction(&W::LocalGet(n as u32));
        }
        body.instruction(&W::Call(link.id(name)?))
            .instruction(&W::End);
        thunks.push(body);
    }
    for f in defs {
        let body = Emitter::new(f, &mut link)
            .finish()
            .map_err(|e| format!("in {}: {e}", f.name))?;
        link.bodies.push(body);
    }
    link.bodies.extend(thunks);
    let init = link.declare("#initialize", &[], None)?;
    let mut b = wasm_encoder::Function::new([]);
    b.instruction(&W::I32Const(link.base as i32))
        .instruction(&W::I32Load(mem(0)))
        .instruction(&W::If(BlockType::Empty))
        .instruction(&W::Return)
        .instruction(&W::End);
    b.instruction(&W::I32Const(link.base as i32))
        .instruction(&W::I32Const(1))
        .instruction(&W::I32Store(mem(0)));
    for t in &m.types {
        let p = link.literal(t.name.as_bytes());
        b.instruction(&W::I32Const(t.id as i32))
            .instruction(&W::I32Const(t.parent_id as i32))
            .instruction(&W::I32Const(p as i32))
            .instruction(&W::I64Const(t.name.len() as i64))
            .instruction(&W::Call(link.id("candle_rt_type_register")?));
    }
    for s in &m.statics {
        if is_ref(s.ty) {
            b.instruction(&W::I32Const(link.statics[&s.name] as i32))
                .instruction(&W::Call(link.id("candle_rt_gc_add_root")?));
        }
    }
    let pending = link.id("candle_rt_exception_has")?;
    for s in &m.static_initializers {
        b.instruction(&W::Call(link.id(&s.function)?))
            .instruction(&W::Call(pending))
            .instruction(&W::If(BlockType::Empty))
            .instruction(&W::Return)
            .instruction(&W::End);
    }
    b.instruction(&W::End);
    link.bodies.push(b);
    if let Some(f) = m
        .functions
        .iter()
        .find(|f| f.name == "main" && !f.is_external)
    {
        let asynchronous = m
            .functions
            .iter()
            .any(|f| f.async_resume && f.name == "main__resume");
        if f.return_type != T::Int && !asynchronous {
            return Err("expected int main() or Future<int> main() async".into());
        }
        let id = link.declare("#start", &[], Some(V::I32))?;
        link.exports.push(("candle_start".into(), id));
        let mut b = wasm_encoder::Function::new([(1, val(f.return_type))]);
        b.instruction(&W::Call(init))
            .instruction(&W::Call(pending))
            .instruction(&W::I32Eqz)
            .instruction(&W::If(BlockType::Empty))
            .instruction(&W::Call(link.id("main")?))
            .instruction(&W::LocalSet(0))
            .instruction(&W::End);
        b.instruction(&W::Call(pending))
            .instruction(&W::If(BlockType::Empty))
            .instruction(&W::Call(link.id("candle_rt_exception_report_unhandled")?))
            .instruction(&W::I32Const(1))
            .instruction(&W::Return)
            .instruction(&W::End);
        b.instruction(&W::LocalGet(0));
        if asynchronous {
            b.instruction(&W::Call(link.id("cw_main_future")?));
        } else {
            b.instruction(&W::I32WrapI64);
        }
        b.instruction(&W::End);
        link.bodies.push(b);
    } else if public.is_empty() {
        return Err("expected a main function or --export".into());
    }
    if !host.is_empty()
        || public
            .iter()
            .any(|f| f.return_type == T::String || f.parameters.iter().any(|p| p.ty == T::String))
    {
        for (name, source) in [
            ("candle_string_alloc", "cw_input_alloc"),
            ("candle_string_adopt", "cw_input_adopt"),
            ("candle_string_bytes", "candle_rt_string_bytes"),
            ("candle_string_length", "candle_rt_string_byte_length"),
            ("candle_string_drop", "cw_release"),
        ] {
            link.exports.push((name.into(), link.id(source)?));
        }
    }
    for f in public {
        let id = link.declare(
            &format!("#export:{}", f.name),
            &params(f),
            result(f.return_type),
        )?;
        link.exports.push((f.name.clone(), id));
        let mut b = wasm_encoder::Function::new([]);
        let check = |b: &mut wasm_encoder::Function| -> Result<(), String> {
            b.instruction(&W::Call(pending))
                .instruction(&W::If(BlockType::Empty));
            if target != Target::Standalone {
                b.instruction(&W::Call(link.id("candle_rt_exception_report_unhandled")?));
            }
            b.instruction(&W::Call(link.id("candle_rt_exception_take")?))
                .instruction(&W::Drop)
                .instruction(&W::Unreachable)
                .instruction(&W::End);
            Ok(())
        };
        b.instruction(&W::Call(init));
        check(&mut b)?;
        for n in 0..f.parameters.len() {
            b.instruction(&W::LocalGet(n as u32));
        }
        b.instruction(&W::Call(link.id(&f.name)?));
        check(&mut b)?;
        if f.return_type == T::String {
            b.instruction(&W::Call(link.id("cw_pin_result")?));
        }
        b.instruction(&W::End);
        link.bodies.push(b);
    }
    link.finish(release)
}
