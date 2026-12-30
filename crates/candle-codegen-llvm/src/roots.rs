use super::is_gc_reference;
use candle_ast::BinaryOperator;
use candle_cir::{CirType, Function, Instruction, Terminator};
use std::collections::HashSet;

/// The same plan controls registration, publication and every return path.
pub(super) struct RootPlan {
    pub(super) values: Vec<bool>,
    pub(super) locals: bool,
    pub(super) profiled: bool,
}

impl RootPlan {
    pub(super) fn new(function: &Function, math_wrappers: &HashSet<&str>) -> Self {
        let mut values: Vec<_> = function
            .value_types
            .iter()
            .copied()
            .map(is_gc_reference)
            .collect();
        // Suspension, frame dispatch and invalid-state returns involve hidden
        // runtime operations. Keep all of their roots, including slot aliases.
        if function.generator_resume || function.generator_close || function.async_resume {
            return Self {
                values,
                locals: true,
                profiled: false,
            };
        }
        let instructions = || function.blocks.iter().flat_map(|block| &block.instructions);
        let mut written = vec![false; function.locals.len()];
        if no_live_roots_needed(function, math_wrappers, true) {
            values.fill(false);
            return Self {
                values,
                locals: false,
                profiled: false,
            };
        }
        for instruction in instructions() {
            if let Instruction::Store { local, .. } = instruction {
                if let Some(slot) = written.get_mut(*local as usize) {
                    *slot = true;
                }
            }
        }
        // An unmodified parameter is rooted by its local slot for the entire
        // invocation. Repeating a load of 'this' needn't pin another copy.
        for instruction in instructions() {
            let result = match instruction {
                Instruction::ConstNull { result } => result,
                Instruction::Load { result, local }
                    if written.get(*local as usize) == Some(&false) =>
                {
                    result
                }
                _ => continue,
            };
            if let Some(rooted) = values.get_mut(*result as usize) {
                *rooted = false;
            }
        }
        Self {
            values,
            locals: true,
            profiled: false,
        }
    }
}

/// Inspect one level of extension wrappers once per module. In particular, a
/// loop body may invoke several math extensions in a single callback.
pub(super) fn verified_wrappers(functions: &[Function]) -> HashSet<&str> {
    let none = HashSet::new();
    functions
        .iter()
        .filter(|f| f.name.starts_with("__reflect_") && no_live_roots_needed(f, &none, false))
        .map(|f| f.name.as_str())
        .collect()
}

/// A checked scalar array read does not allocate on success. On a bounds
/// error the runtime may collect while building the exception, but has
/// finished using the array. Elide roots only when that path immediately
/// exits this frame. Never propagate this exemption to callers or wrappers:
/// they can still have live references on the exceptional edge.
fn no_live_roots_needed(
    function: &Function,
    math_wrappers: &HashSet<&str>,
    allow_terminal_read: bool,
) -> bool {
    if function.is_external
        || function.generator_resume
        || function.generator_close
        || function.async_resume
    {
        return false;
    }
    // These are the only two constants that can reach the exceptional
    // branch of the checked integer helpers (zero and MIN / -1). Index SSA
    // definitions once, independently of block order.
    let mut safe_divisors = vec![false; function.value_types.len()];
    for op in function.blocks.iter().flat_map(|block| &block.instructions) {
        if let Instruction::ConstInt { result, value } = op {
            if let Some(slot) = safe_divisors.get_mut(*result as usize) {
                *slot = *value != 0 && *value != -1;
            }
        }
    }
    function.blocks.iter().all(|block| {
        if !matches!(
            block.terminator,
            Terminator::Return(_)
                | Terminator::Jump(_)
                | Terminator::Branch { .. }
                | Terminator::ExceptionReturn
                | Terminator::Unreachable
        ) {
            return false;
        }
        let mut instructions = block.instructions.as_slice();
        if allow_terminal_read {
            if let (
                [prefix @ .., Instruction::ArrayGetFlat { .. }, Instruction::ExceptionHas { result }],
                Terminator::Branch { condition, then_block, .. },
            ) = (instructions, &block.terminator) {
                if condition == result && function.blocks.get(*then_block as usize).is_some_and(|exit| {
                    exit.id == *then_block && exit.instructions.is_empty()
                        && matches!(exit.terminator, Terminator::ExceptionReturn)
                }) {
                    instructions = prefix;
                }
            }
        }
        instructions.iter().all(|op| safe_instruction(op, function, math_wrappers, &safe_divisors))
    })
}

fn safe_instruction(
    instruction: &Instruction,
    function: &Function,
    math_wrappers: &HashSet<&str>,
    safe_divisors: &[bool],
) -> bool {
    use Instruction::*;
    let safe_divisor = |id: &u32| safe_divisors.get(*id as usize) == Some(&true);
    match instruction {
        ConstInt { .. }
        | ConstDouble { .. }
        | ConstBool { .. }
        | ConstChar { .. }
        | ConstNull { .. }
        | Load { .. }
        | Store { .. }
        | StaticLoad { .. }
        | StaticStore { .. }
        | FieldGet { .. }
        | FieldSet { .. }
        | ClosureCaptureGet { .. }
        | IntToDouble { .. }
        | IntToChar { .. }
        | CharToInt { .. }
        | Unary { .. }
        | Phi { .. }
        | ListLength { .. }
        | MapLength { .. }
        | SetLength { .. }
        | StringLength { .. }
        | ExceptionHas { .. } => true,
        CheckedIntDivide { right, .. } | CheckedIntRemainder { right, .. } => safe_divisor(right),
        Binary {
            operator,
            left,
            right,
            ..
        } => match operator {
            BinaryOperator::Divide | BinaryOperator::Remainder | BinaryOperator::FloorDivide => {
                match function.value_types.get(*left as usize) {
                    Some(CirType::Double) => *operator != BinaryOperator::FloorDivide,
                    Some(CirType::Int) => safe_divisor(right),
                    _ => false,
                }
            }
            BinaryOperator::Power => false,
            _ => true,
        },
        Call {
            function: callee, ..
        } => match callee.as_str() {
            "mathSqrt" | "mathExp" | "mathLog" | "mathSin" | "mathCos" | "mathFloor"
            | "mathCeil" | "mathAbs" | "mathPow" => true,
            name => math_wrappers.contains(name),
        },
        _ => false,
    }
}
