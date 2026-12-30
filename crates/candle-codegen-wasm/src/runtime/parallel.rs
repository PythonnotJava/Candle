//! Marshal structured parallel work into the same worker ABI used by Panum.
//! Scratch storage belongs to this invocation, including nested worker calls.
use super::*;
use candle_cir::{ParallelReductionOp as Reduction, ParallelTaskCall};

const SLOT: MemArg = MemArg {
    offset: 0,
    align: 3,
    memory_index: 0,
};

pub(super) fn emit(e: &mut Emitter<'_>, i: &I) -> Result<(), String> {
    match *i {
        I::ParallelSignal { signal, .. } => {
            e.i32(signal as i32);
            e.call("candle_rt_parallel_signal")
        }
        I::ParallelRun {
            ref tasks,
            ref dependencies,
            ..
        } => sections(e, tasks, dependencies),
        I::ParallelForRun {
            ref function,
            closure,
            start,
            end,
            reduction_local: None,
            ..
        } => {
            if closure.is_some() {
                return Err("non-reducing parallel loop uses a captured task".into());
            }
            e.ptr(function)?;
            e.get(start);
            e.get(end);
            checked(e, "candle_rt_parallel_for")
        }
        I::ParallelForRun {
            ref function,
            closure,
            start,
            end,
            reduction_local: Some(local),
            reduction,
            ..
        } => reduce(
            e,
            function,
            closure,
            start,
            end,
            local,
            reduction.unwrap_or(Reduction::Add),
        ),
        _ => unreachable!("only parallel instructions are routed here"),
    }
}

// The boolean describes whether the job was correctly submitted. A user
// exception is propagated independently by the CIR check which follows it.
fn checked(e: &mut Emitter<'_>, symbol: &str) -> Result<(), String> {
    e.call(symbol)?;
    e.op(W::I32Eqz);
    e.op(W::If(BlockType::Empty));
    e.call("candle_rt_parallel_abort")?;
    e.op(W::Unreachable);
    e.op(W::End);
    Ok(())
}

fn sections(
    e: &mut Emitter<'_>,
    tasks: &[ParallelTaskCall],
    deps: &[(u32, u32)],
) -> Result<(), String> {
    if tasks.is_empty() {
        return Ok(());
    }
    let bytes = tasks
        .len()
        .checked_add(deps.len())
        .and_then(|size| size.checked_mul(8))
        .and_then(|size| u32::try_from(size).ok())
        .ok_or("parallel section arrays exceed Wasm memory")?;
    e.reserve(bytes);

    // Arrays of function indices, environment pointers, then packed edges.
    let envs = 4 * tasks.len() as u32;
    let edges = 2 * envs;
    for (i, task) in tasks.iter().enumerate() {
        let offset = 4 * i as u32;
        e.scratch(0);
        e.ptr(&task.function)?;
        e.op(W::I32Store(mem(offset)));
        e.scratch(0);
        if let Some(id) = task.closure {
            e.get(id);
        } else {
            e.i32(0);
        }
        e.op(W::I32Store(mem(envs + offset)));
    }
    for (i, &(signal, task)) in deps.iter().enumerate() {
        e.scratch(0);
        e.i64(((signal as i64) << 32) | i64::from(task));
        e.op(W::I64Store(MemArg {
            offset: u64::from(edges) + 8 * i as u64,
            ..SLOT
        }));
    }
    e.scratch(0);
    e.scratch(envs);
    e.i64(tasks.len() as i64);
    if deps.is_empty() {
        checked(e, "candle_rt_parallel_run")
    } else {
        e.scratch(edges);
        e.i64(deps.len() as i64);
        checked(e, "candle_rt_parallel_run_deps")
    }
}

fn reduce(
    e: &mut Emitter<'_>,
    function: &str,
    closure: Option<ValueId>,
    start: ValueId,
    end: ValueId,
    local: u32,
    op: Reduction,
) -> Result<(), String> {
    let real = match e.f.locals.get(local as usize).map(|l| l.ty) {
        Some(T::Double) => true,
        Some(T::Int) => false,
        _ => return Err(format!("invalid reduction local {local}")),
    };
    if real || closure.is_some() {
        // Capturing kernels and all double kernels accept the environment
        // explicitly. The runtime folds the incoming accumulator exactly once.
        e.scratch(0);
        e.load_local(local);
        e.op(if real {
            W::F64Store(SLOT)
        } else {
            W::I64Store(SLOT)
        });
        e.ptr(function)?;
        if let Some(id) = closure {
            e.get(id);
        } else {
            e.i32(0);
        }
        e.get(start);
        e.get(end);
        e.scratch(0);
        e.i64(if op == Reduction::Subtract {
            4
        } else {
            op.runtime_op()
        });
        checked(
            e,
            if real {
                "candle_rt_parallel_fold_double"
            } else {
                "candle_rt_parallel_fold_int"
            },
        )?;
        e.scratch(0);
        e.op(if real {
            W::F64Load(SLOT)
        } else {
            W::I64Load(SLOT)
        });
        e.store_local(local);
    } else {
        // An uncaptured integer kernel takes just the index and returns a
        // subtotal. The caller combines the seed after a successful join.
        e.ptr(function)?;
        e.get(start);
        e.get(end);
        e.scratch(0);
        e.i64(op.runtime_op());
        checked(e, "candle_rt_parallel_for_reduce")?;
        e.call("candle_rt_exception_has")?;
        e.op(W::I32Eqz);
        e.op(W::If(BlockType::Empty));
        e.load_local(local);
        e.scratch(0);
        e.op(W::I64Load(SLOT));
        match op {
            Reduction::Add => e.op(W::I64Add),
            Reduction::Subtract => e.op(W::I64Sub),
            Reduction::Multiply => e.op(W::I64Mul),
            Reduction::Min | Reduction::Max => {
                let subtotal = e.temp(V::I64);
                e.op(W::LocalTee(subtotal));
                e.load_local(local);
                e.op(W::LocalGet(subtotal));
                e.op(if op == Reduction::Min {
                    W::I64LtS
                } else {
                    W::I64GtS
                });
                e.op(W::Select);
            }
        }
        e.store_local(local);
        e.op(W::End);
    }
    Ok(())
}
