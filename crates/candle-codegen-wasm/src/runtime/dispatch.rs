//! Wasm validates both the table index and the complete type of a callee.
//! CIR already records the receiver/environment parameter in parameter_types.
use super::*;

pub(super) fn emit(e: &mut Emitter<'_>, instruction: &I) -> Result<(), String> {
    let (result, return_type) = match instruction {
        I::CallIndirect {
            result,
            callee,
            return_type,
            parameter_types,
            arguments,
        } => {
            if parameter_types.len() != arguments.len() + 1 {
                return Err("closure signature is missing its environment or argument".into());
            }
            let index = e.temp(V::I32);
            e.get(*callee);
            e.call("candle_rt_closure_function")?;
            e.op(W::LocalTee(index));
            e.op(W::I32Eqz);
            e.op(W::If(wasm_encoder::BlockType::Empty));
            e.call("candle_rt_null_function_call")?;
            e.op(W::Unreachable);
            e.op(W::End);

            e.get(*callee);
            for &id in arguments {
                e.get(id);
            }
            e.op(W::LocalGet(index));
            indirect(e, parameter_types, *return_type);
            (*result, *return_type)
        }
        I::VirtualCall {
            result,
            object,
            candidates,
            return_type,
            parameter_types,
            arguments,
        } => {
            let Some(((_, first), others)) = candidates.split_first() else {
                return Err("virtual call has no implementation".into());
            };
            if parameter_types.len() != arguments.len() {
                return Err("virtual call has an inconsistent argument list".into());
            }
            for &id in arguments {
                e.get(id);
            }
            if others.is_empty() {
                e.call(first)?;
            } else {
                // Use the first candidate for subclasses without a separate
                // override. Later, more specific entries win on an exact match.
                let actual = e.temp(V::I32);
                e.get(*object);
                e.call("candle_rt_type_id")?;
                e.op(W::I32WrapI64);
                e.op(W::LocalSet(actual));
                e.ptr(first)?;
                for (type_id, target) in others {
                    e.ptr(target)?;
                    e.op(W::LocalGet(actual));
                    e.i32(*type_id as i32);
                    e.op(W::I32Ne);
                    e.op(W::Select);
                }
                indirect(e, parameter_types, *return_type);
            }
            (*result, *return_type)
        }
        _ => unreachable!("only indirect calls are routed here"),
    };
    match (result, return_type) {
        (Some(_), T::Void) => return Err("void indirect call cannot produce a value".into()),
        (Some(id), _) => e.set(id),
        (None, T::Void) => {}
        (None, _) => e.op(W::Drop),
    }
    Ok(())
}

fn indirect(e: &mut Emitter<'_>, params: &[T], result: T) {
    let types: Vec<_> = params.iter().copied().map(val).collect();
    let type_index = e.sig(&types, (result != T::Void).then(|| val(result)));
    e.op(W::CallIndirect {
        type_index,
        table_index: 0,
    });
}
