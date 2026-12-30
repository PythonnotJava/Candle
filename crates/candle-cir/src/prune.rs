//! Whole-program reachability for native executables.

use super::{CirType, FIRST_CLASS_ID, Function, Instruction, Module, Terminator};
use std::collections::{HashMap, HashSet};

/// Remove unreachable definitions before LLVM generation and native library selection.
///
/// Only apply to a linked executable. Library exports and the Web entry points have
/// different roots. Keep the order and numeric IDs of the survivors, including the
/// order of eager static initializers. Inspect every block, including continuations
/// entered by the runtime outside ordinary control flow.
pub fn prune_native(module: &mut Module) {
    let mut pending: HashMap<_, _> = module
        .functions
        .iter()
        .enumerate()
        .map(|(index, f)| (f.name.as_str(), index))
        .collect();
    if !pending.contains_key("main") || pending.len() != module.functions.len() {
        // Avoid silently turning a library into an empty program, or hiding
        // conflicting symbols that the backend must diagnose.
        return;
    }

    let mut refs = References::default();
    refs.calls.push("main");
    for init in &module.static_initializers {
        if let Some(&i) = pending.get(init.function.as_str()) {
            if scalar_initializer(&module.functions[i], &init.name) {
                refs.constants.insert(&init.name, &init.function);
                continue;
            }
        }
        // Even an initializer whose result is never read can perform I/O or throw.
        refs.calls.push(&init.function);
        refs.statics.insert(&init.name);
    }
    let mut live = vec![false; module.functions.len()];
    while let Some(name) = refs.calls.pop() {
        // Already visited, or an intrinsic with no corresponding CIR definition.
        let Some(index) = pending.remove(name) else {
            continue;
        };
        live[index] = true;
        refs.function(&module.functions[index]);
    }
    module.statics.retain(|field| {
        if refs.statics.contains(field.name.as_str()) {
            refs.ty(field.ty);
            true
        } else {
            false
        }
    });

    // Runtime primitives can allocate objects and raise exceptions without any
    // allocation instruction at the call site. Keep the reserved IDs, plus every
    // ancestor needed for typeOf, casts, catch and parent traversal.
    let mut parents = HashMap::with_capacity(module.types.len());
    for ty in &module.types {
        parents.insert(ty.id, ty.parent_id);
        if ty.id < FIRST_CLASS_ID {
            refs.types.insert(ty.id);
        }
    }
    let mut work: Vec<_> = refs.types.iter().copied().collect();
    while let Some(id) = work.pop() {
        if let Some(&parent) = parents.get(&id) {
            if parent != 0 && refs.types.insert(parent) {
                work.push(parent);
            }
        }
    }
    module.types.retain(|ty| refs.types.contains(&ty.id));
    module
        .static_initializers
        .retain(|init| !pending.contains_key(init.function.as_str()));
    let mut keep = live.into_iter();
    module.functions.retain(|_| keep.next().unwrap());
}

/// The only optional initializer is a literal scalar stored into its own slot.
/// Allocations, calls, potentially trapping arithmetic and other writes stay eager.
fn scalar_initializer(f: &Function, field: &str) -> bool {
    use Instruction::*;
    let [block] = f.blocks.as_slice() else {
        return false;
    };
    matches!(block.terminator, Terminator::Return(None))
        && matches!(block.instructions.as_slice(),
            [ConstInt { result, .. } | ConstDouble { result, .. } |
             ConstBool { result, .. } | ConstChar { result, .. },
             StaticStore { name, value }] if name == field && result == value)
}

#[derive(Default)]
struct References<'a> {
    calls: Vec<&'a str>,
    constants: HashMap<&'a str, &'a str>,
    statics: HashSet<&'a str>,
    types: HashSet<u32>,
}

impl<'a> References<'a> {
    fn ty(&mut self, ty: CirType) {
        if let CirType::Object(id) = ty {
            self.types.insert(id);
        }
    }

    fn function(&mut self, f: &'a Function) {
        self.ty(f.return_type);
        for parameter in &f.parameters {
            self.ty(parameter.ty);
        }
        for local in &f.locals {
            self.ty(local.ty);
        }
        for &ty in &f.value_types {
            self.ty(ty);
        }
        for block in &f.blocks {
            for op in &block.instructions {
                self.instruction(op);
            }
            match block.terminator {
                Terminator::AsyncComplete { value_type, .. }
                | Terminator::StreamYield { value_type, .. } => self.ty(value_type),
                _ => {}
            }
        }
    }

    fn instruction(&mut self, op: &'a Instruction) {
        use Instruction::*;
        match op {
            // Function values and closures also cover callbacks handed to native
            // libraries. The LLVM emitter creates ABI adapters for ConstFunction.
            Call { function, .. }
            | ConstFunction { function, .. }
            | ClosureNew { function, .. }
            | ParallelForRun { function, .. } => self.calls.push(function),
            ParallelRun { tasks, .. } => {
                self.calls
                    .extend(tasks.iter().map(|task| task.function.as_str()));
            }
            GeneratorNew {
                type_id,
                resume_function,
                close_function,
                ..
            }
            | StreamNew {
                type_id,
                resume_function,
                close_function,
                ..
            } => {
                self.calls.push(resume_function);
                self.calls.push(close_function);
                self.types.insert(*type_id);
            }
            AsyncFutureNew {
                type_id,
                resume_function,
                ..
            } => {
                self.calls.push(resume_function);
                self.types.insert(*type_id);
            }
            VirtualCall {
                return_type,
                parameter_types,
                ..
            }
            | CallIndirect {
                return_type,
                parameter_types,
                ..
            } => {
                self.ty(*return_type);
                for &ty in parameter_types {
                    self.ty(ty);
                }
                if let VirtualCall { candidates, .. } = op {
                    // Dispatch is generated from the full list, including inherited
                    // implementations, and can receive a subtype from external code.
                    for (class, method) in candidates {
                        self.types.insert(*class);
                        self.calls.push(method);
                    }
                }
            }
            StaticLoad { name, .. } | StaticStore { name, .. } => {
                if self.statics.insert(name) {
                    if let Some(init) = self.constants.get(name.as_str()) {
                        self.calls.push(init);
                    }
                }
            }
            CellNew { value_type: ty, .. }
            | BoxValue {
                source_type: ty, ..
            }
            | TypeAssert {
                target_type: ty, ..
            } => self.ty(*ty),
            ExceptionMatches {
                expected_type: id, ..
            }
            | StringIteratorNew { type_id: id, .. }
            | ListNew { type_id: id, .. }
            | ListIteratorNew { type_id: id, .. }
            | SetNew { type_id: id, .. }
            | SetToList { type_id: id, .. }
            | MapNew { type_id: id, .. }
            | MapKeys { type_id: id, .. }
            | MapValues { type_id: id, .. }
            | ObjectNew { type_id: id, .. }
            | ArrayAllocate { type_id: id, .. }
            | ArrayFromBuffer { type_id: id, .. }
            | StreamRequestNext {
                future_type_id: id, ..
            }
            | FutureDelayed {
                future_type_id: id, ..
            }
            | HttpGet {
                future_type_id: id, ..
            }
            | HttpGetResponse {
                future_type_id: id, ..
            }
            | HttpPost {
                future_type_id: id, ..
            }
            | ListDir {
                list_type_id: id, ..
            }
            | Argv {
                list_type_id: id, ..
            }
            | FileHandleReadLines {
                list_type_id: id, ..
            }
            | FileHandleReadBytes {
                list_type_id: id, ..
            }
            | ArrayShape {
                list_type_id: id, ..
            }
            | StdCall {
                list_type_id: id, ..
            } => {
                self.types.insert(*id);
            }
            _ => {}
        }
    }
}
