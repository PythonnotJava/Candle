/// A failed access can go straight to a plain exception return. For catch,
/// cleanup and phi targets the generic wrapper retains the original CFG.
fn list_exception_exit(function: &Function, block: &BasicBlock) -> Option<(ValueId, BlockId)> {
    let [Instruction::ListGet { result, .. }, Instruction::ExceptionHas { result: pending }] =
        block.instructions.last_chunk::<2>()? else { return None; };
    let Terminator::Branch { condition, then_block, else_block } = block.terminator else {
        return None;
    };
    let fail = function.blocks.get(then_block as usize)?;
    let ok = function.blocks.get(else_block as usize)?;
    if condition != *pending || fail.id != then_block || ok.id != else_block ||
        !fail.instructions.is_empty() || !matches!(fail.terminator, Terminator::ExceptionReturn) ||
        ok.instructions.iter().any(|op| matches!(op, Instruction::Phi { .. })) {
        return None;
    }
    Some((*result, then_block))
}

// Instructions that introduce a guard create extra LLVM blocks. A phi must
// name the source of the actual branch, not the original CIR entry label.
fn phi_predecessor(function: &Function, id: BlockId) -> Result<String, CodegenError> {
    let block = function.blocks.get(id as usize).filter(|block| block.id == id)
        .or_else(|| function.blocks.iter().find(|block| block.id == id))
        .ok_or_else(|| error(format!("invalid phi predecessor {id}")))?;
    for instruction in block.instructions.iter().rev() {
        match instruction {
            Instruction::CallIndirect { callee, .. } => return Ok(format!("closure_call_{callee}")),
            Instruction::AsyncAwaitedValue { result, .. } => return Ok(format!("async_awaited_value_{result}")),
            Instruction::ParallelRun { id, .. } => return Ok(format!("parallel_continue_{id}")),
            Instruction::ParallelForRun { id, .. } => return Ok(format!("parallel_for_continue_{id}")),
            _ => {}
        }
    }
    Ok(format!("bb{id}"))
}

fn emit_instruction(
    output: &mut String,
    instruction: &Instruction,
    function: &Function,
    signatures: &HashMap<&str, &Function>,
    strings: &HashMap<String, usize>,
    site: usize,
    pointer_align: u8,
    inline_lists: bool,
    list_checks: bool,
    range_guard: Option<(ValueId, BlockId)>,
) -> Result<(), CodegenError> {
    match instruction {
        Instruction::ConstInt { result, value } => {
            writeln!(output, "  %v{result} = add i64 0, {value}").unwrap()
        }
        Instruction::ConstDouble { result, value } => writeln!(
            output,
            "  %v{result} = fadd double 0.0, {}",
            llvm_float(*value)
        )
        .unwrap(),
        Instruction::ConstBool { result, value } => writeln!(
            output,
            "  %v{result} = or i1 false, {}",
            if *value { "true" } else { "false" }
        )
        .unwrap(),
        Instruction::ConstChar { result, value } => {
            writeln!(output, "  %v{result} = add i32 0, {}", *value as u32).unwrap()
        }
        Instruction::ConstNull { result } => writeln!(output, "  %v{result} = bitcast ptr null to ptr").unwrap(),
        Instruction::ConstFunction { result, function: target } => {
            // Function values use the same runtime representation as capturing
            // closures. A top-level function is a closure with an empty
            // environment, keeping the indirect-call ABI uniform.
            // 顶层函数没有 closure env 参数 → 走 `__candle_fnval_<name>` 适配 thunk
            //（见 emit_llvm 里的 emit_function_value_thunk）。lambda 本身已是 closure ABI。
            writeln!(output, "  %v{result} = call ptr @candle_rt_closure_new(ptr @__candle_fnval_{}, i64 0, i64 0)", llvm_symbol(target)).unwrap();
        }
        Instruction::ExceptionSet { value } => writeln!(output, "  call void @candle_rt_exception_set(ptr %v{value})").unwrap(),
        Instruction::ExceptionHas { result } if list_checks => {
            writeln!(output, "  %pending_{result} = load ptr, ptr %pending_slot, align 8, !tbaa !4").unwrap();
            writeln!(output, "  %v{result} = icmp ne ptr %pending_{result}, null").unwrap();
        }
        Instruction::ExceptionHas { result } => writeln!(output, "  %v{result} = call i1 @candle_rt_exception_has()").unwrap(),
        Instruction::ExceptionTake { result } => writeln!(output, "  %v{result} = call ptr @candle_rt_exception_take()").unwrap(),
        Instruction::ExceptionMatches { result, value, expected_type } => writeln!(output, "  %v{result} = call i1 @candle_rt_exception_matches(ptr %v{value}, i32 {expected_type})").unwrap(),
        Instruction::CellNew { result, value, value_type } => {
            emit_closure_slot(output, function, *value, 0)?;
            writeln!(output, "  %v{result} = call ptr @candle_rt_cell_new(i64 %closure_slot_{value}, i1 {})", if is_gc_reference(*value_type) || *value_type == CirType::Function { "true" } else { "false" }).unwrap();
        }
        Instruction::CellGet { result, cell } => {
            writeln!(output, "  %cell_raw_{result} = call i64 @candle_rt_cell_get(ptr %v{cell})").unwrap();
            match value_type(function,*result)? { ty if is_gc_reference(ty) || ty==CirType::Function => writeln!(output,"  %v{result} = inttoptr i64 %cell_raw_{result} to ptr").unwrap(), CirType::Bool=>writeln!(output,"  %v{result} = trunc i64 %cell_raw_{result} to i1").unwrap(), CirType::Char=>writeln!(output,"  %v{result} = trunc i64 %cell_raw_{result} to i32").unwrap(), CirType::Double=>writeln!(output,"  %v{result} = bitcast i64 %cell_raw_{result} to double").unwrap(), _=>writeln!(output,"  %v{result} = add i64 0, %cell_raw_{result}").unwrap() }
        }
        Instruction::CellSet { result, cell, value } => {
            emit_closure_slot(output,function,*value,0)?;
            writeln!(output,"  call void @candle_rt_cell_set(ptr %v{cell}, i64 %closure_slot_{value})").unwrap();
            match value_type(function,*result)? { CirType::Double=>writeln!(output,"  %v{result} = fadd double 0.0, %v{value}").unwrap(), CirType::Bool=>writeln!(output,"  %v{result} = or i1 false, %v{value}").unwrap(), CirType::Char=>writeln!(output,"  %v{result} = add i32 0, %v{value}").unwrap(), ty if is_gc_reference(ty)||ty==CirType::Function=>writeln!(output,"  %v{result} = bitcast ptr %v{value} to ptr").unwrap(), _=>writeln!(output,"  %v{result} = add i64 0, %v{value}").unwrap() }
        }
        Instruction::ClosureNew { result, function: target, captures, reference_mask } => {
            writeln!(output, "  %v{result} = call ptr @candle_rt_closure_new(ptr @{}, i64 {}, i64 {})", llvm_symbol(native_function_name(target)), captures.len(), reference_mask).unwrap();
            for (index, capture) in captures.iter().enumerate() {
                emit_closure_slot(output, function, *capture, index)?;
                writeln!(output, "  call void @candle_rt_closure_set(ptr %v{result}, i64 {index}, i64 %closure_slot_{capture})").unwrap();
            }
        }
        Instruction::ClosureCaptureGet { result, closure, index } => {
            writeln!(output, "  %closure_raw_{result} = call i64 @candle_rt_closure_get(ptr %v{closure}, i64 {index})").unwrap();
            match value_type(function, *result)? {
                ty if is_gc_reference(ty) || ty == CirType::Function => writeln!(output, "  %v{result} = inttoptr i64 %closure_raw_{result} to ptr").unwrap(),
                CirType::Bool => writeln!(output, "  %v{result} = trunc i64 %closure_raw_{result} to i1").unwrap(),
                CirType::Char => writeln!(output, "  %v{result} = trunc i64 %closure_raw_{result} to i32").unwrap(),
                CirType::Double => writeln!(output, "  %v{result} = bitcast i64 %closure_raw_{result} to double").unwrap(),
                _ => writeln!(output, "  %v{result} = add i64 0, %closure_raw_{result}").unwrap(),
            }
        }
        Instruction::ConstString { result, value } => {
            let index = strings
                .get(value)
                .ok_or_else(|| error("missing emitted string constant"))?;
            writeln!(output, "  %str_data_{result} = getelementptr inbounds [{} x i8], ptr @.candle.str.{index}, i64 0, i64 0", value.len() + 1).unwrap();
            writeln!(output, "  %v{result} = call ptr @candle_rt_string_from_utf8(ptr %str_data_{result}, i64 {})", value.len()).unwrap();
        }
        Instruction::StringConcat { result, left, right } => {
            writeln!(output, "  %v{result} = call ptr @candle_rt_string_concat(ptr %v{left}, ptr %v{right})").unwrap();
        }
        Instruction::StringLength { result, object } => writeln!(output, "  %v{result} = call i64 @candle_rt_string_length(ptr %v{object})").unwrap(),
        Instruction::StringCodePointAt { result, object, index } => writeln!(output, "  %v{result} = call i32 @candle_rt_string_code_point_at(ptr %v{object}, i64 %v{index})").unwrap(),
        Instruction::StringSubstring { result, object, start, end } => writeln!(output, "  %v{result} = call ptr @candle_rt_string_substring(ptr %v{object}, i64 %v{start}, i64 %v{end})").unwrap(),
        Instruction::StringContains { result, object, needle } => writeln!(output, "  %v{result} = call i1 @candle_rt_string_contains(ptr %v{object}, ptr %v{needle})").unwrap(),
        Instruction::StringStartsWith { result, object, prefix } => writeln!(output, "  %v{result} = call i1 @candle_rt_string_starts_with(ptr %v{object}, ptr %v{prefix})").unwrap(),
        Instruction::StringEndsWith { result, object, suffix } => writeln!(output, "  %v{result} = call i1 @candle_rt_string_ends_with(ptr %v{object}, ptr %v{suffix})").unwrap(),
        Instruction::StringIteratorNew { result, type_id, string } => writeln!(output, "  %v{result} = call ptr @candle_rt_string_iterator_new(i32 {type_id}, ptr %v{string})").unwrap(),
        Instruction::StringIteratorMoveNext { result, iterator } => writeln!(output, "  %v{result} = call i1 @candle_rt_string_iterator_move_next(ptr %v{iterator})").unwrap(),
        Instruction::StringIteratorCurrent { result, iterator } => { writeln!(output, "  %string_iterator_current_raw_{result} = call i64 @candle_rt_string_iterator_current(ptr %v{iterator})").unwrap(); writeln!(output, "  %v{result} = trunc i64 %string_iterator_current_raw_{result} to i32").unwrap(); },
        Instruction::StreamNew { result, type_id, resume_function, close_function, slot_count, reference_mask } => writeln!(output, "  %v{result} = call ptr @candle_rt_stream_new(i32 {type_id}, ptr @{}, ptr @{}, i64 {slot_count}, i64 {reference_mask})", llvm_symbol(native_function_name(resume_function)), llvm_symbol(native_function_name(close_function))).unwrap(),
        Instruction::StreamSetSlot { stream, index, value } => { emit_map_slot(output, function, *value, "stream_set_slot")?; writeln!(output, "  call void @candle_rt_stream_set_slot(ptr %v{stream}, i64 {index}, i64 %stream_set_slot_{value})").unwrap(); }
        Instruction::StreamRequestNext { result, stream, future_type_id } => writeln!(output, "  %v{result} = call ptr @candle_rt_stream_request_next(ptr %v{stream}, i32 {future_type_id})").unwrap(),
        Instruction::StreamCurrent { result, stream } => {
            writeln!(output, "  %stream_current_raw_{result} = call i64 @candle_rt_stream_current(ptr %v{stream})").unwrap();
            match value_type(function,*result)? { ty if is_gc_reference(ty)||ty==CirType::Function => writeln!(output,"  %v{result} = inttoptr i64 %stream_current_raw_{result} to ptr").unwrap(), CirType::Double=>writeln!(output,"  %v{result} = bitcast i64 %stream_current_raw_{result} to double").unwrap(), CirType::Bool=>writeln!(output,"  %v{result} = trunc i64 %stream_current_raw_{result} to i1").unwrap(), CirType::Char=>writeln!(output,"  %v{result} = trunc i64 %stream_current_raw_{result} to i32").unwrap(), _=>writeln!(output,"  %v{result} = add i64 0, %stream_current_raw_{result}").unwrap() }
        }
        Instruction::StreamCancel { stream } => { writeln!(output, "  %stream_cancelled_{stream} = call i1 @candle_rt_stream_cancel(ptr %v{stream})").unwrap(); }
        Instruction::GeneratorNew { result, type_id, resume_function, close_function, slot_count, reference_mask } => writeln!(output, "  %v{result} = call ptr @candle_rt_generator_new(i32 {type_id}, ptr @{}, ptr @{}, i64 {slot_count}, i64 {reference_mask})", llvm_symbol(native_function_name(resume_function)), llvm_symbol(native_function_name(close_function))).unwrap(),
        Instruction::GeneratorSetSlot { generator, index, value } => { emit_map_slot(output, function, *value, "generator_set_slot")?; writeln!(output, "  call void @candle_rt_generator_set_slot(ptr %v{generator}, i64 {index}, i64 %generator_set_slot_{value})").unwrap(); }
        Instruction::AsyncFutureNew { result, type_id, resume_function, slot_count, reference_mask } => writeln!(output, "  %v{result} = call ptr @candle_rt_async_future_new(i32 {type_id}, ptr @{}, i64 {slot_count}, i64 {reference_mask})", llvm_symbol(native_function_name(resume_function))).unwrap(),
        Instruction::AsyncSetSlot { future, index, value } => { emit_map_slot(output, function, *value, "async_set_slot")?; writeln!(output, "  call void @candle_rt_async_set_slot(ptr %v{future}, i64 {index}, i64 %async_set_slot_{value})").unwrap(); }
        Instruction::AsyncSchedule { future } => { writeln!(output, "  %async_scheduled_{future} = call i1 @candle_rt_async_schedule(ptr %v{future})").unwrap(); }
        Instruction::AsyncAwaitedValue { result, owner } => {
            writeln!(output, "  %async_awaited_{result} = call ptr @{}(ptr %v{owner})", if function.async_resume && function.generator_resume { "candle_rt_stream_awaited" } else { "candle_rt_async_awaited" }).unwrap();
            writeln!(output, "  %async_awaited_state_{result} = call i64 @candle_rt_future_state(ptr %async_awaited_{result})").unwrap();
            writeln!(output, "  %async_awaited_failed_{result} = icmp eq i64 %async_awaited_state_{result}, 2").unwrap();
            writeln!(output, "  br i1 %async_awaited_failed_{result}, label %async_awaited_fail_{result}, label %async_awaited_value_{result}").unwrap();
            writeln!(output, "async_awaited_fail_{result}:").unwrap();
            writeln!(output, "  %async_awaited_error_{result} = call ptr @candle_rt_future_error(ptr %async_awaited_{result})").unwrap();
            writeln!(output, "  call void @candle_rt_exception_set(ptr %async_awaited_error_{result})").unwrap();
            writeln!(output, "  br label %async_awaited_value_{result}").unwrap();
            writeln!(output, "async_awaited_value_{result}:").unwrap();
            writeln!(output, "  %async_raw_{result} = call i64 @candle_rt_future_value(ptr %async_awaited_{result})").unwrap();
            match value_type(function,*result)? { ty if is_gc_reference(ty)||ty==CirType::Function => writeln!(output,"  %v{result} = inttoptr i64 %async_raw_{result} to ptr").unwrap(), CirType::Double=>writeln!(output,"  %v{result} = bitcast i64 %async_raw_{result} to double").unwrap(), CirType::Bool=>writeln!(output,"  %v{result} = trunc i64 %async_raw_{result} to i1").unwrap(), CirType::Char=>writeln!(output,"  %v{result} = trunc i64 %async_raw_{result} to i32").unwrap(), _=>writeln!(output,"  %v{result} = add i64 0, %async_raw_{result}").unwrap() }
        }
        Instruction::GeneratorMoveNext { result, generator } => writeln!(output, "  %v{result} = call i1 @candle_rt_generator_move_next(ptr %v{generator})").unwrap(),
        Instruction::GeneratorClose { generator } => writeln!(output, "  %generator_closed_{generator} = call i1 @candle_rt_generator_close(ptr %v{generator})").unwrap(),
        Instruction::GeneratorCurrent { result, generator } => {
            writeln!(output, "  %generator_current_raw_{result} = call i64 @candle_rt_generator_current(ptr %v{generator})").unwrap();
            match value_type(function, *result)? { ty if is_gc_reference(ty)||ty==CirType::Function => writeln!(output,"  %v{result} = inttoptr i64 %generator_current_raw_{result} to ptr").unwrap(), CirType::Double=>writeln!(output,"  %v{result} = bitcast i64 %generator_current_raw_{result} to double").unwrap(), CirType::Bool=>writeln!(output,"  %v{result} = trunc i64 %generator_current_raw_{result} to i1").unwrap(), CirType::Char=>writeln!(output,"  %v{result} = trunc i64 %generator_current_raw_{result} to i32").unwrap(), _=>writeln!(output,"  %v{result} = add i64 0, %generator_current_raw_{result}").unwrap() }
        },
        Instruction::ListGet { result, object, index } => {
            if let Some((_, exit)) = range_guard.filter(|(id, _)| id == result) {
                writeln!(output, "  %list_len_{result} = call i64 @candle_rt_list_length(ptr %v{object}), !tbaa !4, !range !6").unwrap();
                writeln!(output, "  %list_valid_{result} = icmp ult i64 %v{index}, %list_len_{result}").unwrap();
                writeln!(output, "  br i1 %list_valid_{result}, label %read_{result}, label %fail_{result}, !prof !3").unwrap();
                writeln!(output, "fail_{result}:").unwrap();
                writeln!(output, "  call i64 @candle_rt_list_get(ptr %v{object}, i64 %v{index})").unwrap();
                writeln!(output, "  br label %bb{exit}").unwrap();
                writeln!(output, "read_{result}:").unwrap();
                writeln!(output, "  %base_{result} = call ptr @candle_rt_list_data(ptr %v{object}), !tbaa !4").unwrap();
                writeln!(output, "  %slot_{result} = getelementptr i64, ptr %base_{result}, i64 %v{index}").unwrap();
                writeln!(output, "  %list_get_raw_{result} = load i64, ptr %slot_{result}, align 8, !tbaa !5").unwrap();
            } else {
                let get = if inline_lists { "__candle_list_get" } else { "candle_rt_list_get" };
                writeln!(output, "  %list_get_raw_{result} = call i64 @{get}(ptr %v{object}, i64 %v{index})").unwrap();
            }
            match value_type(function, *result)? { ty if is_gc_reference(ty) => writeln!(output, "  %v{result} = inttoptr i64 %list_get_raw_{result} to ptr").unwrap(), CirType::Bool => writeln!(output, "  %v{result} = trunc i64 %list_get_raw_{result} to i1").unwrap(), CirType::Char => writeln!(output, "  %v{result} = trunc i64 %list_get_raw_{result} to i32").unwrap(), CirType::Double => writeln!(output, "  %v{result} = bitcast i64 %list_get_raw_{result} to double").unwrap(), _ => writeln!(output, "  %v{result} = add i64 0, %list_get_raw_{result}").unwrap() }
        }
        Instruction::ListSet { object, index, value } => {
            let set = if inline_lists { "__candle_list_set" } else { "candle_rt_list_set" };
            let conversion = match value_type(function, *value)? {
                ty if is_gc_reference(ty) => Some("ptrtoint ptr"),
                CirType::Bool => Some("zext i1"),
                CirType::Char => Some("zext i32"),
                CirType::Double => Some("bitcast double"),
                _ => None,
            };
            let raw = if let Some(op) = conversion {
                writeln!(output, "  %list_set_raw_{value} = {op} %v{value} to i64").unwrap();
                format!("%list_set_raw_{value}")
            } else {
                format!("%v{value}")
            };
            writeln!(output, "  %list_set_ok_{value} = call i1 @{set}(ptr %v{object}, i64 %v{index}, i64 {raw})").unwrap();
        }
        Instruction::ListRemove { result, object, value } => {
            match value_type(function, *value)? { ty if is_gc_reference(ty) => { writeln!(output, "  %list_remove_raw_{value} = ptrtoint ptr %v{value} to i64").unwrap(); writeln!(output, "  %v{result} = call i1 @candle_rt_list_remove(ptr %v{object}, i64 %list_remove_raw_{value})").unwrap(); }, CirType::Bool => { writeln!(output, "  %list_remove_raw_{value} = zext i1 %v{value} to i64").unwrap(); writeln!(output, "  %v{result} = call i1 @candle_rt_list_remove(ptr %v{object}, i64 %list_remove_raw_{value})").unwrap(); }, CirType::Char => { writeln!(output, "  %list_remove_raw_{value} = zext i32 %v{value} to i64").unwrap(); writeln!(output, "  %v{result} = call i1 @candle_rt_list_remove(ptr %v{object}, i64 %list_remove_raw_{value})").unwrap(); }, CirType::Double => { writeln!(output, "  %list_remove_raw_{value} = bitcast double %v{value} to i64").unwrap(); writeln!(output, "  %v{result} = call i1 @candle_rt_list_remove(ptr %v{object}, i64 %list_remove_raw_{value})").unwrap(); }, _ => writeln!(output, "  %v{result} = call i1 @candle_rt_list_remove(ptr %v{object}, i64 %v{value})").unwrap() }
        }
        Instruction::MapNew { result, type_id, keys_are_references, values_are_references } => writeln!(output, "  %v{result} = call ptr @candle_rt_map_new(i32 {type_id}, i1 {}, i1 {})", if *keys_are_references { "true" } else { "false" }, if *values_are_references { "true" } else { "false" }).unwrap(),
        Instruction::MapLength { result, object } => writeln!(output, "  %v{result} = call i64 @candle_rt_map_length(ptr %v{object})").unwrap(),
        Instruction::MapGet { result, object, key } => {
            let key_ty = value_type(function, *key)?; let raw = format!("%map_key_raw_{key}");
            match key_ty { ty if is_gc_reference(ty) => writeln!(output, "  {raw} = ptrtoint ptr %v{key} to i64").unwrap(), CirType::Bool => writeln!(output, "  {raw} = zext i1 %v{key} to i64").unwrap(), CirType::Char => writeln!(output, "  {raw} = zext i32 %v{key} to i64").unwrap(), CirType::Double => writeln!(output, "  {raw} = bitcast double %v{key} to i64").unwrap(), _ => writeln!(output, "  {raw} = add i64 0, %v{key}").unwrap() }
            writeln!(output, "  %map_value_raw_{result} = call i64 @candle_rt_map_get(ptr %v{object}, i64 {raw})").unwrap();
            match value_type(function, *result)? { ty if is_gc_reference(ty) => writeln!(output, "  %v{result} = inttoptr i64 %map_value_raw_{result} to ptr").unwrap(), CirType::Bool => writeln!(output, "  %v{result} = trunc i64 %map_value_raw_{result} to i1").unwrap(), CirType::Char => writeln!(output, "  %v{result} = trunc i64 %map_value_raw_{result} to i32").unwrap(), CirType::Double => writeln!(output, "  %v{result} = bitcast i64 %map_value_raw_{result} to double").unwrap(), _ => writeln!(output, "  %v{result} = add i64 0, %map_value_raw_{result}").unwrap() }
        }
        Instruction::MapSet { object, key, value } => { emit_map_slot(output, function, *key, "map_set_key")?; emit_map_slot(output, function, *value, "map_set_value")?; writeln!(output, "  call void @candle_rt_map_set(ptr %v{object}, i64 %map_set_key_{key}, i64 %map_set_value_{value})").unwrap(); }
        Instruction::MapContainsKey { result, object, key } | Instruction::MapRemove { result, object, key } => { emit_map_slot(output, function, *key, "map_op_key")?; let runtime = if matches!(instruction, Instruction::MapContainsKey { .. }) { "candle_rt_map_contains_key" } else { "candle_rt_map_remove" }; writeln!(output, "  %v{result} = call i1 @{runtime}(ptr %v{object}, i64 %map_op_key_{key})").unwrap(); }
        Instruction::MapKeys { result, type_id, object } => writeln!(output, "  %v{result} = call ptr @candle_rt_map_keys(i32 {type_id}, ptr %v{object})").unwrap(),
        Instruction::MapValues { result, type_id, object } => writeln!(output, "  %v{result} = call ptr @candle_rt_map_values(i32 {type_id}, ptr %v{object})").unwrap(),
        Instruction::SetToList { result, type_id, object } => writeln!(output, "  %v{result} = call ptr @candle_rt_set_to_list(i32 {type_id}, ptr %v{object})").unwrap(),
        Instruction::ListDir { result, path, list_type_id } => writeln!(output, "  %v{result} = call ptr @candle_rt_list_dir(ptr %v{path}, i32 {list_type_id})").unwrap(),
        Instruction::StdCall { result, symbol, arguments, list_type_id } => {
            // The primitive table already told CIR the signature; here we only
            // need the argument LLVM types. Booleans cross the FFI boundary as
            // i1, which is what `llvm_type` gives for CirType::Bool.
            let argument_types: Vec<CirType> = arguments
                .iter()
                .map(|argument| value_type(function, *argument))
                .collect::<Result<Vec<_>, _>>()?;
            let return_type = result
                .map(|value| value_type(function, value))
                .transpose()?
                .unwrap_or(CirType::Void);
            // Lists cross as ptr; the list type id is passed as an extra i32 so
            // the runtime can allocate the right specialized object.
            let passes_list_id = matches!(return_type, CirType::Ptr) && *list_type_id != 0;
            if let Some(result) = result {
                write!(output, "  %v{result} = ").unwrap();
            } else {
                output.push_str("  ");
            }
            write!(output, "call {} @{symbol}(", llvm_type(return_type)).unwrap();
            for (index, argument) in arguments.iter().enumerate() {
                if index > 0 {
                    output.push_str(", ");
                }
                write!(
                    output,
                    "{} %v{argument}",
                    llvm_type(argument_types[index])
                )
                .unwrap();
            }
            if passes_list_id {
                if !arguments.is_empty() {
                    output.push_str(", ");
                }
                write!(output, "i32 {list_type_id}").unwrap();
            }
            writeln!(output, ")").unwrap();
        }
        Instruction::Argv { result, list_type_id } => writeln!(output, "  %v{result} = call ptr @candle_rt_argv(i32 {list_type_id})").unwrap(),
        Instruction::SetNew { result, type_id, elements_are_references } => writeln!(output, "  %v{result} = call ptr @candle_rt_set_new(i32 {type_id}, i1 {})", if *elements_are_references { "true" } else { "false" }).unwrap(),
        Instruction::SetLength { result, object } => writeln!(output, "  %v{result} = call i64 @candle_rt_set_length(ptr %v{object})").unwrap(),
        Instruction::SetAdd { result, object, value } | Instruction::SetContains { result, object, value } | Instruction::SetRemove { result, object, value } => {
            let runtime = match instruction { Instruction::SetAdd { .. } => "candle_rt_set_add", Instruction::SetContains { .. } => "candle_rt_set_contains", _ => "candle_rt_set_remove" };
            match value_type(function, *value)? { ty if is_gc_reference(ty) => { writeln!(output, "  %set_raw_{value} = ptrtoint ptr %v{value} to i64").unwrap(); writeln!(output, "  %v{result} = call i1 @{runtime}(ptr %v{object}, i64 %set_raw_{value})").unwrap(); }, CirType::Bool => { writeln!(output, "  %set_raw_{value} = zext i1 %v{value} to i64").unwrap(); writeln!(output, "  %v{result} = call i1 @{runtime}(ptr %v{object}, i64 %set_raw_{value})").unwrap(); }, CirType::Char => { writeln!(output, "  %set_raw_{value} = zext i32 %v{value} to i64").unwrap(); writeln!(output, "  %v{result} = call i1 @{runtime}(ptr %v{object}, i64 %set_raw_{value})").unwrap(); }, CirType::Double => { writeln!(output, "  %set_raw_{value} = bitcast double %v{value} to i64").unwrap(); writeln!(output, "  %v{result} = call i1 @{runtime}(ptr %v{object}, i64 %set_raw_{value})").unwrap(); }, _ => writeln!(output, "  %v{result} = call i1 @{runtime}(ptr %v{object}, i64 %v{value})").unwrap() }
        }
        Instruction::ListIteratorNew { result, type_id, list } => writeln!(output, "  %v{result} = call ptr @candle_rt_list_iterator_new(i32 {type_id}, ptr %v{list})").unwrap(),
        Instruction::ListIteratorMoveNext { result, iterator } => writeln!(output, "  %v{result} = call i1 @candle_rt_list_iterator_move_next(ptr %v{iterator})").unwrap(),
        Instruction::ListIteratorCurrent { result, iterator } => {
            writeln!(output, "  %iterator_current_raw_{result} = call i64 @candle_rt_list_iterator_current(ptr %v{iterator})").unwrap();
            match value_type(function, *result)? { ty if is_gc_reference(ty) => writeln!(output, "  %v{result} = inttoptr i64 %iterator_current_raw_{result} to ptr").unwrap(), CirType::Bool => writeln!(output, "  %v{result} = trunc i64 %iterator_current_raw_{result} to i1").unwrap(), CirType::Char => writeln!(output, "  %v{result} = trunc i64 %iterator_current_raw_{result} to i32").unwrap(), CirType::Double => writeln!(output, "  %v{result} = bitcast i64 %iterator_current_raw_{result} to double").unwrap(), _ => writeln!(output, "  %v{result} = add i64 0, %iterator_current_raw_{result}").unwrap() }
        }
        Instruction::StdWrite { value, stderr, newline } => writeln!(output, "  call void @candle_rt_{}_write(ptr %v{value}, i1 {})", if *stderr { "stderr" } else { "stdout" }, if *newline { 1 } else { 0 }).unwrap(),
        Instruction::FutureDelayed { result, microseconds, future_type_id } => writeln!(output, "  %v{result} = call ptr @candle_rt_future_delayed(i32 {future_type_id}, i64 %v{microseconds})").unwrap(),
        Instruction::HttpGet { result, url, future_type_id } => writeln!(output, "  %v{result} = call ptr @candle_rt_http_get_future(ptr %v{url}, i32 {future_type_id})").unwrap(),
        Instruction::HttpGetResponse { result, url, future_type_id } => writeln!(output, "  %v{result} = call ptr @candle_rt_http_get_response_future(ptr %v{url}, i32 {future_type_id})").unwrap(),
        Instruction::HttpPost { result, url, body, content_type, future_type_id } => writeln!(output, "  %v{result} = call ptr @candle_rt_http_post_response_future(ptr %v{url}, ptr %v{body}, ptr %v{content_type}, i32 {future_type_id})").unwrap(),
        Instruction::HttpResponseStatus { result, response } => writeln!(output, "  %v{result} = call i64 @candle_rt_http_response_status(ptr %v{response})").unwrap(),
        Instruction::HttpResponseBody { result, response } => writeln!(output, "  %v{result} = call ptr @candle_rt_http_response_body(ptr %v{response})").unwrap(),
        Instruction::HttpResponseHeader { result, response, name } => writeln!(output, "  %v{result} = call ptr @candle_rt_http_response_header(ptr %v{response}, ptr %v{name})").unwrap(),
        Instruction::FileOpen { result,path,mode,content_type,encoding } => writeln!(output,"  %v{result} = call ptr @candle_rt_file_open(ptr %v{path}, i64 %v{mode}, i64 %v{content_type}, i64 %v{encoding})").unwrap(),
        Instruction::FileHandleRead {result,handle} => writeln!(output,"  %v{result} = call ptr @candle_rt_file_read(ptr %v{handle})").unwrap(),
        Instruction::FileHandleReadLine {result,handle} => writeln!(output,"  %v{result} = call ptr @candle_rt_file_read_line(ptr %v{handle})").unwrap(),
        Instruction::FileHandleReadLines {result,handle,list_type_id} => writeln!(output,"  %v{result} = call ptr @candle_rt_file_read_lines(ptr %v{handle}, i32 {list_type_id})").unwrap(),
        Instruction::FileHandleReadBytes {result,handle,count,list_type_id} => writeln!(output,"  %v{result} = call ptr @candle_rt_file_read_bytes(ptr %v{handle}, i64 %v{count}, i32 {list_type_id})").unwrap(),
        Instruction::FileHandleWriteBytes {handle,bytes} => writeln!(output,"  call void @candle_rt_file_write_bytes(ptr %v{handle}, ptr %v{bytes})").unwrap(),
        Instruction::FileHandleWrite {handle,value,newline} => writeln!(output,"  call void @candle_rt_file_write(ptr %v{handle}, ptr %v{value}, i1 {})",if *newline{1}else{0}).unwrap(),
        Instruction::FileHandleFlush {handle} => writeln!(output,"  call void @candle_rt_file_flush(ptr %v{handle})").unwrap(), Instruction::FileHandleClose {handle} => writeln!(output,"  call void @candle_rt_file_close(ptr %v{handle})").unwrap(),
        Instruction::FileHandleState {result,handle,kind} => writeln!(output,"  %v{result} = call i1 @candle_rt_file_{}(ptr %v{handle})",match kind{0=>"closed",1=>"readable",2=>"writable",_=>"seekable"}).unwrap(),
        Instruction::FileHandleTell {result,handle} => writeln!(output,"  %v{result} = call i64 @candle_rt_file_tell(ptr %v{handle})").unwrap(),
        Instruction::FileHandleSeek {result,handle,offset,origin} => writeln!(output,"  %v{result} = call i64 @candle_rt_file_seek(ptr %v{handle}, i64 %v{offset}, i64 %v{origin})").unwrap(),
        Instruction::FileHandleTruncate {handle,length} => writeln!(output,"  call void @candle_rt_file_truncate(ptr %v{handle}, i64 %v{length})").unwrap(),
        Instruction::FileExists { result, path } => writeln!(output, "  %v{result} = call i1 @candle_rt_file_exists(ptr %v{path})").unwrap(),
        Instruction::FileLength { result, path } => writeln!(output, "  %v{result} = call i64 @candle_rt_file_length(ptr %v{path})").unwrap(),
        Instruction::FileLastModified { result, path } => writeln!(output, "  %v{result} = call i64 @candle_rt_file_last_modified(ptr %v{path})").unwrap(),
        Instruction::FileCopy { path, destination } => writeln!(output, "  call void @candle_rt_file_copy(ptr %v{path}, ptr %v{destination})").unwrap(),
        Instruction::FileRename { path, destination } => writeln!(output, "  call void @candle_rt_file_rename(ptr %v{path}, ptr %v{destination})").unwrap(),
        Instruction::FileReadText { result, path } => writeln!(output, "  %v{result} = call ptr @candle_rt_file_read_text(ptr %v{path})").unwrap(),
        Instruction::FileWriteText { path, value, append } => writeln!(output, "  call void @candle_rt_file_write_text(ptr %v{path}, ptr %v{value}, i1 {})", if *append { 1 } else { 0 }).unwrap(),
        Instruction::FileDelete { path } => writeln!(output, "  call void @candle_rt_file_delete(ptr %v{path})").unwrap(),
        Instruction::ObjectHash { result, object } => writeln!(output, "  %v{result} = call i64 @candle_rt_object_hash(ptr %v{object})").unwrap(),
        Instruction::ObjectRuntimeType { result, object } => writeln!(output, "  %v{result} = call ptr @candle_rt_type_of(ptr %v{object})").unwrap(),
        Instruction::TypeId { result, object } => writeln!(output, "  %v{result} = call i64 @candle_rt_type_id(ptr %v{object})").unwrap(),
        Instruction::TypeName { result, object } => writeln!(output, "  %v{result} = call ptr @candle_rt_type_name(ptr %v{object})").unwrap(),
        Instruction::TypeParent { result, object } => writeln!(output, "  %v{result} = call ptr @candle_rt_type_parent_object(ptr %v{object})").unwrap(),
        Instruction::ListNew { result, type_id, elements_are_references } => writeln!(output, "  %v{result} = call ptr @candle_rt_list_new(i32 {type_id}, i1 {})", if *elements_are_references { "true" } else { "false" }).unwrap(),
        Instruction::ListLength { result, object } => {
            let scope = if inline_lists { ", !tbaa !4, !range !6" } else { "" };
            writeln!(output, "  %v{result} = call i64 @candle_rt_list_length(ptr %v{object}){scope}").unwrap();
        }
        Instruction::ListAdd { object, value } => {
            match value_type(function, *value)? {
                ty if is_gc_reference(ty) => { writeln!(output, "  %list_raw_{value} = ptrtoint ptr %v{value} to i64").unwrap(); writeln!(output, "  call void @candle_rt_list_add(ptr %v{object}, i64 %list_raw_{value})").unwrap(); },
                CirType::Bool => { writeln!(output, "  %list_raw_{value} = zext i1 %v{value} to i64").unwrap(); writeln!(output, "  call void @candle_rt_list_add(ptr %v{object}, i64 %list_raw_{value})").unwrap(); },
                CirType::Char => { writeln!(output, "  %list_raw_{value} = zext i32 %v{value} to i64").unwrap(); writeln!(output, "  call void @candle_rt_list_add(ptr %v{object}, i64 %list_raw_{value})").unwrap(); },
                CirType::Double => { writeln!(output, "  %list_raw_{value} = bitcast double %v{value} to i64").unwrap(); writeln!(output, "  call void @candle_rt_list_add(ptr %v{object}, i64 %list_raw_{value})").unwrap(); },
                _ => writeln!(output, "  call void @candle_rt_list_add(ptr %v{object}, i64 %v{value})").unwrap(),
            }
        }
        Instruction::ListContains { result, object, value } => {
            match value_type(function, *value)? {
                ty if is_gc_reference(ty) => { writeln!(output, "  %list_find_raw_{value} = ptrtoint ptr %v{value} to i64").unwrap(); writeln!(output, "  %v{result} = call i1 @candle_rt_list_contains(ptr %v{object}, i64 %list_find_raw_{value})").unwrap(); },
                CirType::Bool => { writeln!(output, "  %list_find_raw_{value} = zext i1 %v{value} to i64").unwrap(); writeln!(output, "  %v{result} = call i1 @candle_rt_list_contains(ptr %v{object}, i64 %list_find_raw_{value})").unwrap(); },
                CirType::Char => { writeln!(output, "  %list_find_raw_{value} = zext i32 %v{value} to i64").unwrap(); writeln!(output, "  %v{result} = call i1 @candle_rt_list_contains(ptr %v{object}, i64 %list_find_raw_{value})").unwrap(); },
                CirType::Double => { writeln!(output, "  %list_find_raw_{value} = bitcast double %v{value} to i64").unwrap(); writeln!(output, "  %v{result} = call i1 @candle_rt_list_contains(ptr %v{object}, i64 %list_find_raw_{value})").unwrap(); },
                _ => writeln!(output, "  %v{result} = call i1 @candle_rt_list_contains(ptr %v{object}, i64 %v{value})").unwrap(),
            }
        }
        Instruction::ObjectNew { result, type_id, field_count, reference_mask } => {
            writeln!(output, "  %v{result} = call ptr @candle_rt_object_new(i32 {type_id}, i64 {field_count}, i64 {reference_mask})").unwrap();
        }
        Instruction::FieldGet { result, object, index } => {
            match value_type(function, *result)? {
                CirType::Double => writeln!(output, "  %v{result} = call double @candle_rt_object_get_f64(ptr %v{object}, i64 {index})").unwrap(),
                ty if is_gc_reference(ty) => writeln!(output, "  %v{result} = call ptr @candle_rt_object_get_ref(ptr %v{object}, i64 {index})").unwrap(),
                CirType::Bool => {
                    writeln!(output, "  %field_raw_{result} = call i64 @candle_rt_object_get_i64(ptr %v{object}, i64 {index})").unwrap();
                    writeln!(output, "  %v{result} = trunc i64 %field_raw_{result} to i1").unwrap();
                }
                CirType::Char => {
                    writeln!(output, "  %field_raw_{result} = call i64 @candle_rt_object_get_i64(ptr %v{object}, i64 {index})").unwrap();
                    writeln!(output, "  %v{result} = trunc i64 %field_raw_{result} to i32").unwrap();
                }
                _ => writeln!(output, "  %v{result} = call i64 @candle_rt_object_get_i64(ptr %v{object}, i64 {index})").unwrap(),
            }
        }
        Instruction::FieldSet { object, index, value } => {
            match value_type(function, *value)? {
                CirType::Double => writeln!(output, "  call void @candle_rt_object_set_f64(ptr %v{object}, i64 {index}, double %v{value})").unwrap(),
                ty if is_gc_reference(ty) => writeln!(output, "  call void @candle_rt_object_set_ref(ptr %v{object}, i64 {index}, ptr %v{value})").unwrap(),
                CirType::Bool => {
                    writeln!(output, "  %field_wide_{value} = zext i1 %v{value} to i64").unwrap();
                    writeln!(output, "  call void @candle_rt_object_set_i64(ptr %v{object}, i64 {index}, i64 %field_wide_{value})").unwrap();
                }
                CirType::Char => {
                    writeln!(output, "  %field_wide_{value} = zext i32 %v{value} to i64").unwrap();
                    writeln!(output, "  call void @candle_rt_object_set_i64(ptr %v{object}, i64 {index}, i64 %field_wide_{value})").unwrap();
                }
                _ => writeln!(output, "  call void @candle_rt_object_set_i64(ptr %v{object}, i64 {index}, i64 %v{value})").unwrap(),
            }
        }
        Instruction::Load { result, local } => {
            let ty = local_type(function, *local)?;
            let scope = if inline_lists { ", !tbaa !4" } else { "" };
            writeln!(
                output,
                "  %v{result} = load {}, ptr %local{}, align {}{scope}",
                llvm_type(ty),
                local,
                llvm_align(ty)
            )
            .unwrap();
        }
        Instruction::Store { local, value } => {
            let ty = local_type(function, *local)?;
            let scope = if inline_lists { ", !tbaa !4" } else { "" };
            writeln!(
                output,
                "  store {} %v{}, ptr %local{}, align {}{scope}",
                llvm_type(ty),
                value,
                local,
                llvm_align(ty)
            )
            .unwrap();
        }
        Instruction::StaticLoad { result, name } => {
            let ty = value_type(function, *result)?;
            writeln!(output, "  %v{result} = load {}, ptr @{}, align {}", llvm_type(ty), llvm_symbol(name), llvm_align(ty)).unwrap();
        }
        Instruction::StaticStore { name, value } => {
            let ty = value_type(function, *value)?;
            writeln!(output, "  store {} %v{}, ptr @{}, align {}", llvm_type(ty), value, llvm_symbol(name), llvm_align(ty)).unwrap();
        }
        Instruction::IntToDouble { result, operand } => {
            writeln!(output, "  %v{result} = sitofp i64 %v{operand} to double").unwrap()
        }
        Instruction::IntToChar { result, operand } => {
            writeln!(output, "  %v{result} = trunc i64 %v{operand} to i32").unwrap()
        }
        Instruction::CharToInt { result, operand } => {
            writeln!(output, "  %v{result} = sext i32 %v{operand} to i64").unwrap()
        }
        Instruction::BoxValue { result, operand, source_type } => {
            let runtime = match source_type { CirType::Int => "candle_rt_box_int", CirType::Double => "candle_rt_box_double", CirType::Bool => "candle_rt_box_bool", CirType::Char => "candle_rt_box_char", _ => return Err(error("unsupported boxing source")) };
            writeln!(output, "  %v{result} = call ptr @{runtime}({} %v{operand})", llvm_type(*source_type)).unwrap();
        }
        Instruction::NullAssert { result, operand } => writeln!(output, "  %v{result} = call ptr @candle_rt_null_assert(ptr %v{operand})").unwrap(),
        Instruction::TypeAssert { result, operand, target_type } => {
            match target_type { CirType::Int => writeln!(output, "  %v{result} = call i64 @candle_rt_unbox_int(ptr %v{operand})").unwrap(), CirType::Double => writeln!(output, "  %v{result} = call double @candle_rt_unbox_double(ptr %v{operand})").unwrap(), CirType::Bool => writeln!(output, "  %v{result} = call i1 @candle_rt_unbox_bool(ptr %v{operand})").unwrap(), CirType::Char => writeln!(output, "  %v{result} = call i32 @candle_rt_unbox_char(ptr %v{operand})").unwrap(), CirType::String => writeln!(output, "  %v{result} = call ptr @candle_rt_assert_ref(ptr %v{operand}, i32 1)").unwrap(), CirType::Object(id) => writeln!(output, "  %v{result} = call ptr @candle_rt_assert_ref(ptr %v{operand}, i32 {id})").unwrap(), _ => return Err(error("unsupported type assertion target")) }
        }
        Instruction::Unary {
            result,
            operator,
            operand,
        } => match operator {
            UnaryOperator::Not => {
                writeln!(output, "  %v{result} = xor i1 %v{operand}, true").unwrap()
            }
            UnaryOperator::Negate => {
                if value_type(function, *result)? == CirType::Double {
                    writeln!(output, "  %v{result} = fneg double %v{operand}").unwrap()
                } else {
                    writeln!(output, "  %v{result} = sub i64 0, %v{operand}").unwrap()
                }
            }
            UnaryOperator::BitwiseNot => {
                writeln!(output, "  %v{result} = xor i64 %v{operand}, -1").unwrap()
            }
            UnaryOperator::Positive => {
                let ty = value_type(function, *result)?;
                if ty == CirType::Double {
                    writeln!(output, "  %v{result} = fadd double 0.0, %v{operand}").unwrap()
                } else {
                    writeln!(output, "  %v{result} = add i64 0, %v{operand}").unwrap()
                }
            }
            _ => return Err(error("mutation must be lowered before LLVM")),
        },
        Instruction::Binary {
            result,
            operator,
            left,
            right,
        } => emit_binary(output, function, *result, *operator, *left, *right)?,
        Instruction::CheckedIntDivide { result, left, right } => writeln!(output, "  %v{result} = call i64 @.candle.int.divide(i64 %v{left}, i64 %v{right})").unwrap(),
        Instruction::CheckedIntRemainder { result, left, right } => writeln!(output, "  %v{result} = call i64 @.candle.int.remainder(i64 %v{left}, i64 %v{right})").unwrap(),
        Instruction::Phi { result, incoming } => {
            let ty = value_type(function, *result)?;
            write!(output, "  %v{result} = phi {} ", llvm_type(ty)).unwrap();
            for (index, (value, block)) in incoming.iter().enumerate() {
                if index > 0 {
                    output.push_str(", ");
                }
                write!(output, "[ %v{value}, %{} ]", phi_predecessor(function, *block)?).unwrap();
            }
            writeln!(output).unwrap();
        }
        Instruction::VirtualCall { result, object, candidates, return_type, parameter_types, arguments } => {
            // 虚拟调用：按对象运行期 type id 从候选表里挑函数指针，再走一次间接调用。
            //
            // 注意两件事（都踩过）：
            //  * 不能为每个候选开基本块：emit_instruction 是「一条指令写一行」，
            //    在这里另开 label 会让后面的 phi 拿到错的前驱（LLVM verifier 直接拒绝）。
            //  * 也不能在 `candidates.len() == 1` 时直接调用第一个候选 —— 那等于
            //    假设「运行期类型一定是那个候选」。一个类没有子类（单候选）时它确实
            //    命中了，但候选表是按「声明它的类」收集的：只要运行期对象是上面那个
            //    类的子类（且自己的 type id 不在表里），直接调用就会跳到错的实现
            //    （parallel_gc_stress 就是这样崩的：-1073741819）。
            //
            // 所以：无条件先算 type id，用一条 select 链挑指针，再间接调用。
            // A read-modify-write can use the same receiver twice (__get__
            // and __set__). Virtual-call temporaries belong to a call site.
            writeln!(output, "  %virtual_type_{site} = call i64 @candle_rt_type_id(ptr %v{object})").unwrap();
            let first = format!("@{}", llvm_symbol(native_function_name(&candidates[0].1)));
            writeln!(output, "  %virtual_fn_{site}_0 = bitcast ptr {first} to ptr").unwrap();
            for (index, (type_id, target)) in candidates.iter().enumerate().skip(1) {
                let slot = format!("@{}", llvm_symbol(native_function_name(target)));
                writeln!(output, "  %virtual_this_{site}_{index} = bitcast ptr {slot} to ptr").unwrap();
                writeln!(
                    output,
                    "  %virtual_pick_{site}_{index} = icmp eq i64 %virtual_type_{site}, {type_id}"
                )
                .unwrap();
                writeln!(
                    output,
                    "  %virtual_fn_{site}_{index} = select i1 %virtual_pick_{site}_{index}, ptr %virtual_this_{site}_{index}, ptr %virtual_fn_{site}_{}",
                    index - 1
                )
                .unwrap();
            }
            let chosen = format!("%virtual_fn_{site}_{}", candidates.len() - 1);
            writeln!(output, "  %virtual_cast_{site} = bitcast ptr {chosen} to ptr").unwrap();
            if let Some(result) = result {
                write!(output, "  %v{result} = ").unwrap();
            } else {
                output.push_str("  ");
            }
            write!(output, "call {} %virtual_cast_{site}(", llvm_type(*return_type)).unwrap();
            for (arg_index, (argument, ty)) in arguments.iter().zip(parameter_types).enumerate() {
                if arg_index > 0 {
                    output.push_str(", ");
                }
                write!(output, "{} %v{}", llvm_type(*ty), argument).unwrap();
            }
            writeln!(output, ")").unwrap();
        }
        Instruction::CallIndirect { result, callee, return_type, parameter_types, arguments } => {
            // `parameter_types` 的首位是环境的 `ptr`（见 CIR 中 ClosureSelf 的构建），
            // 而 `arguments` 只含实参。曾经把 `parameter_types` 从第 0 位开始和
            // `arguments` 的 zip 起来，导致实参类型错位（int 被装箱成指针）。
            // 环境自己作为第一个 LLVM 参数直接传入，实参按 `parameter_types[1..]` 对齐。
            writeln!(output, "  %closure_fn_{callee} = call ptr @candle_rt_closure_function(ptr %v{callee})").unwrap();
            // 可空函数值（`void Function()?`）为 null 时调用，报一个可读的运行时错误，
            // 而不是跳到空地址（之前会静默返回或崩溃）。
            writeln!(output, "  %closure_null_{callee} = icmp eq ptr %closure_fn_{callee}, null").unwrap();
            writeln!(output, "  br i1 %closure_null_{callee}, label %closure_null_trap_{callee}, label %closure_call_{callee}").unwrap();
            writeln!(output, "closure_null_trap_{callee}:").unwrap();
            writeln!(output, "  call void @candle_rt_null_function_call()").unwrap();
            writeln!(output, "  unreachable").unwrap();
            writeln!(output, "closure_call_{callee}:").unwrap();
            if let Some(result) = result { write!(output, "  %v{result} = ").unwrap(); } else { output.push_str("  "); }
            write!(output, "call {} %closure_fn_{}(ptr %v{}", llvm_type(*return_type), callee, callee).unwrap();
            for (argument, ty) in arguments.iter().zip(parameter_types.iter().skip(1)) { write!(output, ", {} %v{}", llvm_type(*ty), argument).unwrap(); }
            writeln!(output, ")").unwrap();
        }
        Instruction::ParallelSignal { signal, .. } => {
            writeln!(output, "  call void @candle_rt_parallel_signal(i32 {signal})").unwrap();
        }
        Instruction::ParallelRun { id, tasks, dependencies } => {
            let count = tasks.len();
            // Every section task is a closure: the lifted function's first
            // parameter is the environment pointer (`ptr`, possibly null when
            // the section captured nothing). Generated code passes two arrays
            // to the runtime — the code pointers and the environments.
            for (index, task) in tasks.iter().enumerate() {
                writeln!(output, "  %parallel_task_slot_{id}_{index} = getelementptr inbounds [{count} x ptr], ptr %parallel_tasks_{id}, i64 0, i64 {index}").unwrap();
                writeln!(output, "  store ptr @{}, ptr %parallel_task_slot_{id}_{index}, align {pointer_align}", llvm_symbol(native_function_name(&task.function))).unwrap();
                writeln!(output, "  %parallel_env_slot_{id}_{index} = getelementptr inbounds [{count} x ptr], ptr %parallel_envs_{id}, i64 0, i64 {index}").unwrap();
                match task.closure {
                    Some(closure) => {
                        writeln!(output, "  store ptr %v{closure}, ptr %parallel_env_slot_{id}_{index}, align {pointer_align}").unwrap();
                    }
                    None => {
                        writeln!(output, "  store ptr null, ptr %parallel_env_slot_{id}_{index}, align {pointer_align}").unwrap();
                    }
                }
            }
            if dependencies.is_empty() {
                writeln!(output, "  %parallel_ok_{id} = call i1 @candle_rt_parallel_run(ptr %parallel_tasks_{id}, ptr %parallel_envs_{id}, i64 {count})").unwrap();
            } else {
                let symbol = dependency_symbol(function, *id);
                writeln!(output, "  %parallel_ok_{id} = call i1 @candle_rt_parallel_run_deps(ptr %parallel_tasks_{id}, ptr %parallel_envs_{id}, i64 {count}, ptr @{symbol}, i64 {})", dependencies.len()).unwrap();
            }
            writeln!(output, "  br i1 %parallel_ok_{id}, label %parallel_continue_{id}, label %parallel_failed_{id}").unwrap();
            writeln!(output, "parallel_failed_{id}:").unwrap();
            writeln!(output, "  call void @candle_rt_parallel_abort()").unwrap();
            writeln!(output, "  unreachable").unwrap();
            writeln!(output, "parallel_continue_{id}:").unwrap();
        }
        Instruction::ParallelForRun { id, function: target, closure, start, end, reduction_local, reduction } => {
            if let Some(local) = reduction_local {
                let is_double = local_type(function, *local)? == CirType::Double;
                if is_double || closure.is_some() {
                    let ty = if is_double { "double" } else { "int" };
                    let env = closure.map_or_else(|| "null".to_string(), |v| format!("%v{v}"));
                    let code = match reduction {
                        Some(ParallelReductionOp::Subtract) => 4,
                        Some(ParallelReductionOp::Multiply) => 1,
                        Some(ParallelReductionOp::Min) => 2,
                        Some(ParallelReductionOp::Max) => 3,
                        _ => 0,
                    };
                    writeln!(output, "  %parallel_for_ok_{id} = call i1 @candle_rt_parallel_fold_{ty}(ptr @{}, ptr {env}, i64 %v{start}, i64 %v{end}, ptr %local{local}, i64 {code})", llvm_symbol(native_function_name(target))).unwrap();
                    writeln!(output, "  br i1 %parallel_for_ok_{id}, label %parallel_for_continue_{id}, label %parallel_for_failed_{id}").unwrap();
                    writeln!(output, "parallel_for_failed_{id}:").unwrap();
                    writeln!(output, "  call void @candle_rt_parallel_abort()").unwrap();
                    writeln!(output, "  unreachable").unwrap();
                    writeln!(output, "parallel_for_continue_{id}:").unwrap();
                    return Ok(());
                }
                // `+=` keeps the original ABI symbol; the other associative ops
                // go through the generic entry point with an op code.
                let op = matches!(reduction, Some(ParallelReductionOp::Add) | None);
                if op {
                    writeln!(output, "  %parallel_for_ok_{id} = call i1 @candle_rt_parallel_for_reduce_add(ptr @{}, i64 %v{start}, i64 %v{end}, ptr %parallel_reduce_slot_{id})", llvm_symbol(native_function_name(target))).unwrap();
                } else {
                    let code = match reduction {
                        Some(ParallelReductionOp::Subtract) => 0,
                        Some(ParallelReductionOp::Multiply) => 1,
                        Some(ParallelReductionOp::Min) => 2,
                        Some(ParallelReductionOp::Max) => 3,
                        _ => 0,
                    };
                    writeln!(output, "  %parallel_for_ok_{id} = call i1 @candle_rt_parallel_for_reduce(ptr @{}, i64 %v{start}, i64 %v{end}, ptr %parallel_reduce_slot_{id}, i64 {code})", llvm_symbol(native_function_name(target))).unwrap();
                }
                writeln!(output, "  br i1 %parallel_for_ok_{id}, label %parallel_for_continue_{id}, label %parallel_for_failed_{id}").unwrap();
                writeln!(output, "parallel_for_failed_{id}:").unwrap();
                writeln!(output, "  call void @candle_rt_parallel_abort()").unwrap();
                writeln!(output, "  unreachable").unwrap();
                writeln!(output, "parallel_for_continue_{id}:").unwrap();
                writeln!(output, "  %parallel_reduce_value_{id} = load i64, ptr %parallel_reduce_slot_{id}, align 8").unwrap();
                writeln!(output, "  %parallel_reduce_initial_{id} = load i64, ptr %local{local}, align 8").unwrap();
                match reduction {
                    Some(ParallelReductionOp::Subtract) => {
                        writeln!(output, "  %parallel_reduce_total_{id} = sub i64 %parallel_reduce_initial_{id}, %parallel_reduce_value_{id}").unwrap();
                    }
                    Some(ParallelReductionOp::Multiply) => {
                        writeln!(output, "  %parallel_reduce_total_{id} = mul i64 %parallel_reduce_initial_{id}, %parallel_reduce_value_{id}").unwrap();
                    }
                    Some(ParallelReductionOp::Min) => {
                        writeln!(output, "  %parallel_reduce_less_{id} = icmp slt i64 %parallel_reduce_initial_{id}, %parallel_reduce_value_{id}").unwrap();
                        writeln!(output, "  %parallel_reduce_total_{id} = select i1 %parallel_reduce_less_{id}, i64 %parallel_reduce_initial_{id}, i64 %parallel_reduce_value_{id}").unwrap();
                    }
                    Some(ParallelReductionOp::Max) => {
                        writeln!(output, "  %parallel_reduce_greater_{id} = icmp sgt i64 %parallel_reduce_initial_{id}, %parallel_reduce_value_{id}").unwrap();
                        writeln!(output, "  %parallel_reduce_total_{id} = select i1 %parallel_reduce_greater_{id}, i64 %parallel_reduce_initial_{id}, i64 %parallel_reduce_value_{id}").unwrap();
                    }
                    _ => {
                        writeln!(output, "  %parallel_reduce_total_{id} = add i64 %parallel_reduce_initial_{id}, %parallel_reduce_value_{id}").unwrap();
                    }
                }
                writeln!(output, "  store i64 %parallel_reduce_total_{id}, ptr %local{local}, align 8").unwrap();
            } else {
                writeln!(output, "  %parallel_for_ok_{id} = call i1 @candle_rt_parallel_for(ptr @{}, i64 %v{start}, i64 %v{end})", llvm_symbol(native_function_name(target))).unwrap();
                writeln!(output, "  br i1 %parallel_for_ok_{id}, label %parallel_for_continue_{id}, label %parallel_for_failed_{id}").unwrap();
                writeln!(output, "parallel_for_failed_{id}:").unwrap();
                writeln!(output, "  call void @candle_rt_parallel_abort()").unwrap();
                writeln!(output, "  unreachable").unwrap();
                writeln!(output, "parallel_for_continue_{id}:").unwrap();
            }
        }
        Instruction::AtomicIntNew { result, initial } => {
            writeln!(output, "  %v{result} = call ptr @candle_rt_atomic_int_new(i64 %v{initial})").unwrap();
        }
        Instruction::AtomicIntLoad { result, object } => {
            writeln!(output, "  %v{result} = call i64 @candle_rt_atomic_int_load(ptr %v{object})").unwrap();
        }
        Instruction::AtomicIntStore { object, value } => {
            writeln!(output, "  call void @candle_rt_atomic_int_store(ptr %v{object}, i64 %v{value})").unwrap();
        }
        Instruction::AtomicIntAdd { result, object, delta } => {
            writeln!(output, "  %v{result} = call i64 @candle_rt_atomic_int_add(ptr %v{object}, i64 %v{delta})").unwrap();
        }
        Instruction::AtomicIntCompareAndSwap { result, object, expected, desired } => {
            writeln!(output, "  %v{result} = call i1 @candle_rt_atomic_int_compare_and_swap(ptr %v{object}, i64 %v{expected}, i64 %v{desired})").unwrap();
        }
        // Panum Array 指令
        Instruction::ArrayAllocate { result, shape, dtype, .. } => {
            writeln!(output, "  %v{result} = call ptr @candle_array_allocate(ptr %v{shape}, i8 {dtype})").unwrap();
        }
        Instruction::ArrayFromBuffer { result, data, shape, .. } => {
            writeln!(output, "  %v{result} = call ptr @candle_array_from_buffer(ptr %v{data}, ptr %v{shape})").unwrap();
        }
        Instruction::ArrayGetFlat { result, array, index } => {
            writeln!(output, "  %v{result} = call double @candle_array_get_flat(ptr %v{array}, i64 %v{index})").unwrap();
        }
        Instruction::ArraySetFlat { array, index, value } => {
            writeln!(output, "  call void @candle_array_set_flat(ptr %v{array}, i64 %v{index}, double %v{value})").unwrap();
        }
        Instruction::ArrayAdd { result, left, right } => {
            writeln!(output, "  %v{result} = call ptr @candle_array_add(ptr %v{left}, ptr %v{right})").unwrap();
        }
        Instruction::ArraySub { result, left, right } => {
            writeln!(output, "  %v{result} = call ptr @candle_array_sub(ptr %v{left}, ptr %v{right})").unwrap();
        }
        Instruction::ArrayMul { result, left, right } => {
            writeln!(output, "  %v{result} = call ptr @candle_array_mul(ptr %v{left}, ptr %v{right})").unwrap();
        }
        Instruction::ArrayDiv { result, left, right } => {
            writeln!(output, "  %v{result} = call ptr @candle_array_div(ptr %v{left}, ptr %v{right})").unwrap();
        }
        Instruction::ArraySum { result, array } => {
            writeln!(output, "  %v{result} = call double @candle_array_sum(ptr %v{array})").unwrap();
        }
        Instruction::ArrayMax { result, array } => {
            writeln!(output, "  %v{result} = call double @candle_array_max(ptr %v{array})").unwrap();
        }
        Instruction::ArrayMin { result, array } => {
            writeln!(output, "  %v{result} = call double @candle_array_min(ptr %v{array})").unwrap();
        }
        Instruction::ArrayConvolve { result, array, kernel, mode } => {
            writeln!(output, "  %v{result} = call ptr @candle_array_convolve(ptr %v{array}, ptr %v{kernel}, i64 %v{mode})").unwrap();
        }
        Instruction::ArrayMatmul { result, left, right } => {
            writeln!(output, "  %v{result} = call ptr @candle_array_matmul(ptr %v{left}, ptr %v{right})").unwrap();
        }
        Instruction::ArraySolve { result, left, right } => {
            writeln!(output, "  %v{result} = call ptr @candle_array_solve(ptr %v{left}, ptr %v{right})").unwrap();
        }
        Instruction::ArrayFastMatmul { result, left, right } => {
            writeln!(output, "  %v{result} = call ptr @candle_array_fast_matmul(ptr %v{left}, ptr %v{right})").unwrap();
        }
        Instruction::ArrayParallelMap { result, array, closure } => {
            writeln!(
                output,
                "  %v{result} = call ptr @candle_array_parallel_map_closure(ptr %v{array}, ptr %v{closure})"
            )
            .unwrap();
        }
        Instruction::ArrayDot { result, left, right } => {
            writeln!(output, "  %v{result} = call double @candle_array_dot(ptr %v{left}, ptr %v{right})").unwrap();
        }
        Instruction::ArraySquaredDeviations { result, array, mean } => {
            writeln!(output, "  %v{result} = call double @candle_array_squared_deviations(ptr %v{array}, double %v{mean})").unwrap();
        }
        Instruction::ArrayTranspose { result, array } => {
            writeln!(output, "  %v{result} = call ptr @candle_array_transpose(ptr %v{array})").unwrap();
        }
        Instruction::ArrayFill { result, array, value } => {
            writeln!(output, "  %v{result} = call ptr @candle_array_fill(ptr %v{array}, double %v{value})").unwrap();
        }
        Instruction::ArrayIota { result, array, start, step } => {
            writeln!(output, "  %v{result} = call ptr @candle_array_iota(ptr %v{array}, double %v{start}, double %v{step})").unwrap();
        }
        Instruction::ArrayCopy { result, array } => {
            writeln!(output, "  %v{result} = call ptr @candle_array_copy(ptr %v{array})").unwrap();
        }
        Instruction::ArrayParallelReduce { result, array, closure, initial } => {
            writeln!(output, "  %v{result} = call double @candle_array_parallel_reduce_closure(ptr %v{array}, ptr %v{closure}, double %v{initial})").unwrap();
        }
        Instruction::ArrayView { result, array, new_shape, strides, offset } => {
            writeln!(output, "  %v{result} = call ptr @candle_array_view(ptr %v{array}, ptr %v{new_shape}, ptr %v{strides}, i64 %v{offset})").unwrap();
        }
        Instruction::ArraySize { result, array } => {
            writeln!(output, "  %v{result} = call i64 @candle_array_size(ptr %v{array})").unwrap();
        }
        Instruction::ArrayNdim { result, array } => {
            writeln!(output, "  %v{result} = call i64 @candle_array_ndim(ptr %v{array})").unwrap();
        }
        Instruction::ArrayDtype { result, array } => {
            writeln!(output, "  %v{result} = call i64 @candle_array_dtype(ptr %v{array})").unwrap();
        }
        Instruction::ArrayShape { result, array, list_type_id } => {
            writeln!(output, "  %v{result} = call ptr @candle_array_shape(ptr %v{array}, i32 {list_type_id})").unwrap();
        }
        Instruction::Call {
            result,
            function: callee,
            arguments,
        } => {
            if callee == "print" {
                let argument = *arguments
                    .first()
                    .ok_or_else(|| error("print requires one argument"))?;
                match value_type(function, argument)? {
                    CirType::Int => {
                        writeln!(output, "  call void @candle_rt_print_int(i64 %v{argument})")
                            .unwrap()
                    }
                    CirType::Double => writeln!(
                        output,
                        "  call void @candle_rt_print_double(double %v{argument})"
                    )
                    .unwrap(),
                    CirType::Bool => {
                        writeln!(output, "  call void @candle_rt_print_bool(i1 %v{argument})")
                            .unwrap()
                    }
                    CirType::Char => writeln!(
                        output,
                        "  call void @candle_rt_print_char(i32 %v{argument})"
                    )
                    .unwrap(),
                    CirType::String => writeln!(output, "  call void @candle_rt_print_string(ptr %v{argument})").unwrap(),
                    CirType::Ptr | CirType::Object(_) => writeln!(output, "  call void @candle_rt_print_exception(ptr %v{argument})").unwrap(),
                    _ => return Err(error("unsupported print argument type")),
                }
            } else if callee == "unimplemented" {
                writeln!(output, "  call void @candle_rt_unimplemented()").unwrap();
            } else if matches!(callee.as_str(), "chr" | "ord" | "typeOf" | "isSubClass" | "identical" | "candle_rt_char_to_string" | "candle_rt_int_to_string" | "candle_rt_double_to_string" | "candle_rt_bool_to_string" | "jsonGetInt" | "jsonGetString" | "now" | "sleep" | "getenv" | "mkdir" | "removePath" | "exit" | "mathSqrt" | "mathExp" | "mathLog" | "mathSin" | "mathCos" | "mathFloor" | "mathCeil" | "mathAbs" | "mathPow" | "Exception__toString") {
                let runtime = match callee.as_str() { "chr" => "candle_rt_chr", "ord" => "candle_rt_ord", "typeOf" => "candle_rt_type_of", "isSubClass" => "candle_rt_is_subclass", "identical" => "candle_rt_identical", "candle_rt_char_to_string" => "candle_rt_char_to_string", "candle_rt_int_to_string" => "candle_rt_int_to_string", "candle_rt_double_to_string" => "candle_rt_double_to_string", "candle_rt_bool_to_string" => "candle_rt_bool_to_string", "jsonGetInt" => "candle_ext_json_get_int", "jsonGetString" => "candle_ext_json_get_string", "now" => "candle_rt_now", "sleep" => "candle_rt_sleep", "getenv" => "candle_rt_getenv", "mkdir" => "candle_rt_mkdir", "removePath" => "candle_rt_remove", "exit" => "candle_rt_exit", "mathSqrt" => "llvm.sqrt.f64", "mathExp" => "candle_rt_math_exp", "mathLog" => "candle_rt_math_log", "mathSin" => "candle_rt_math_sin", "mathCos" => "candle_rt_math_cos", "mathFloor" => "llvm.floor.f64", "mathCeil" => "llvm.ceil.f64", "mathAbs" => "llvm.fabs.f64", "mathPow" => "candle_rt_math_pow", "Exception__toString" => "candle_rt_exception_to_string", _ => unreachable!() };
                let return_type = result.map(|value| value_type(function, value)).transpose()?.unwrap_or(CirType::Void);
                if let Some(result) = result { write!(output, "  %v{result} = ").unwrap(); } else { output.push_str("  "); }
                write!(output, "call {} @{}(", llvm_type(return_type), runtime).unwrap();
                for (index, argument) in arguments.iter().enumerate() {
                    if index > 0 { output.push_str(", "); }
                    write!(output, "{} %v{}", llvm_type(value_type(function, *argument)?), argument).unwrap();
                }
                writeln!(output, ")").unwrap();
            } else {
                let signature = signatures
                    .get(callee.as_str())
                    .ok_or_else(|| error(format!("missing signature for `{callee}`")))?;
                if let Some(result) = result {
                    write!(output, "  %v{result} = ").unwrap();
                } else {
                    output.push_str("  ");
                }
                write!(
                    output,
                    "call {} @{}(",
                    llvm_type(signature.return_type),
                    native_abi::symbol(signature)
                )
                .unwrap();
                for (index, (argument, parameter)) in
                    arguments.iter().zip(&signature.parameters).enumerate()
                {
                    if index > 0 {
                        output.push_str(", ");
                    }
                    write!(output, "{} %v{}", llvm_type(parameter.ty), argument).unwrap();
                }
                writeln!(output, ")").unwrap();
            }
        }
    }
    Ok(())
}

fn emit_binary(
    output: &mut String,
    function: &Function,
    result: ValueId,
    operator: BinaryOperator,
    left: ValueId,
    right: ValueId,
) -> Result<(), CodegenError> {
    use BinaryOperator::*;
    let operand_type = value_type(function, left)?;
    if operand_type == CirType::String && matches!(operator, Equal | NotEqual) {
        writeln!(
            output,
            "  %string_equal_{result} = call i1 @candle_rt_string_equal(ptr %v{left}, ptr %v{right})"
        )
        .unwrap();
        if operator == Equal {
            writeln!(output, "  %v{result} = or i1 false, %string_equal_{result}").unwrap();
        } else {
            writeln!(output, "  %v{result} = xor i1 %string_equal_{result}, true").unwrap();
        }
        return Ok(());
    }
    if is_gc_reference(operand_type) && matches!(operator, Equal | NotEqual) {
        let predicate = if operator == Equal { "eq" } else { "ne" };
        writeln!(
            output,
            "  %v{result} = icmp {predicate} ptr %v{left}, %v{right}"
        )
        .unwrap();
        return Ok(());
    }
    // Integer operations use the same guarded helpers for ordinary expressions
    // and compound assignments. Checked failures still set a Candle exception.
    if matches!(operator, Power | FloorDivide)
        || (operand_type == CirType::Int && matches!(operator, Divide | Remainder))
    {
        let (symbol, ty) = if operand_type == CirType::Double {
            match operator {
                Power => ("candle_rt_double_pow", "double"),
                _ => ("candle_rt_double_floordiv", "double"),
            }
        } else {
            match operator {
                Power => ("candle_rt_int_pow", "i64"),
                Divide => (".candle.int.divide", "i64"),
                Remainder => (".candle.int.remainder", "i64"),
                _ => (".candle.int.floordiv", "i64"),
            }
        };
        writeln!(output, "  %v{result} = call {ty} @{symbol}({ty} %v{left}, {ty} %v{right})").unwrap();
        return Ok(());
    }
    let instruction = match (operand_type, operator) {
        (CirType::Double, Add) => "fadd double",
        (CirType::Double, Subtract) => "fsub double",
        (CirType::Double, Multiply) => "fmul double",
        (CirType::Double, Divide) => "fdiv double",
        (CirType::Double, Remainder) => "frem double",
        (CirType::Double, Equal) => "fcmp oeq double",
        (CirType::Double, NotEqual) => "fcmp une double",
        (CirType::Double, Less) => "fcmp olt double",
        (CirType::Double, LessEqual) => "fcmp ole double",
        (CirType::Double, Greater) => "fcmp ogt double",
        (CirType::Double, GreaterEqual) => "fcmp oge double",
        (CirType::Char, Equal) => "icmp eq i32",
        (CirType::Char, NotEqual) => "icmp ne i32",
        (CirType::Char, Less) => "icmp ult i32",
        (CirType::Char, LessEqual) => "icmp ule i32",
        (CirType::Char, Greater) => "icmp ugt i32",
        (CirType::Char, GreaterEqual) => "icmp uge i32",

        // `bool` 的比较必须走 i1：下面 `(_, Equal) => "icmp eq i64"` 的兜底
        // 会把 i1 值当 i64 比，LLVM verifier 报
        // 「'%vX' defined with type 'i1' but expected 'i64'」。
        //
        // 之前只给 bool 配了 and/or，`==` / `!=` 落到兜底分支 —— 于是
        // 「对象的 bool 字段 != static bool 字段」这种写法编不过
        // （Grandeur 里 `date.open != lastOpen` 就踩在这个上）。
        (CirType::Bool, Equal) => "icmp eq i1",
        (CirType::Bool, NotEqual) => "icmp ne i1",
        (_, Add) => "add i64",
        (_, Subtract) => "sub i64",
        (_, Multiply) => "mul i64",
        (_, Equal) => "icmp eq i64",
        (_, NotEqual) => "icmp ne i64",
        (_, Less) => "icmp slt i64",
        (_, LessEqual) => "icmp sle i64",
        (_, Greater) => "icmp sgt i64",
        (_, GreaterEqual) => "icmp sge i64",
        (_, BitwiseAnd) => "and i64",
        (_, BitwiseOr) => "or i64",
        (_, BitwiseXor) => "xor i64",
        (_, ShiftLeft) => "shl i64",
        (_, ShiftRight) => "ashr i64",
        (_, UnsignedShiftRight) => "lshr i64",
        (CirType::Bool, LogicalAnd) => "and i1",
        (CirType::Bool, LogicalOr) => "or i1",
        _ => return Err(error("unsupported binary operation")),
    };
    if matches!(operator, ShiftLeft | ShiftRight | UnsignedShiftRight) {
        // LLVM produces poison for negative counts or counts >= the bit width.
        // Candle's shifts wrap the count just like the interpreter's i64 ops.
        writeln!(output, "  %shift_{result} = and i64 %v{right}, 63").unwrap();
        writeln!(output, "  %v{result} = {instruction} %v{left}, %shift_{result}").unwrap();
    } else {
        writeln!(output, "  %v{result} = {instruction} %v{left}, %v{right}").unwrap();
    }
    Ok(())
}

fn emit_closure_slot(
    output: &mut String,
    function: &Function,
    value: ValueId,
    _index: usize,
) -> Result<(), CodegenError> {
    match value_type(function, value)? {
        ty if is_gc_reference(ty) || ty == CirType::Function => writeln!(
            output,
            "  %closure_slot_{value} = ptrtoint ptr %v{value} to i64"
        )
        .unwrap(),
        CirType::Bool => {
            writeln!(output, "  %closure_slot_{value} = zext i1 %v{value} to i64").unwrap()
        }
        CirType::Char => writeln!(
            output,
            "  %closure_slot_{value} = zext i32 %v{value} to i64"
        )
        .unwrap(),
        CirType::Double => writeln!(
            output,
            "  %closure_slot_{value} = bitcast double %v{value} to i64"
        )
        .unwrap(),
        _ => writeln!(output, "  %closure_slot_{value} = add i64 0, %v{value}").unwrap(),
    }
    Ok(())
}

fn emit_map_slot(
    output: &mut String,
    function: &Function,
    value: ValueId,
    prefix: &str,
) -> Result<(), CodegenError> {
    match value_type(function, value)? {
        ty if is_gc_reference(ty) => writeln!(
            output,
            "  %{prefix}_{value} = ptrtoint ptr %v{value} to i64"
        )
        .unwrap(),
        CirType::Bool => {
            writeln!(output, "  %{prefix}_{value} = zext i1 %v{value} to i64").unwrap()
        }
        CirType::Char => {
            writeln!(output, "  %{prefix}_{value} = zext i32 %v{value} to i64").unwrap()
        }
        CirType::Double => writeln!(
            output,
            "  %{prefix}_{value} = bitcast double %v{value} to i64"
        )
        .unwrap(),
        _ => writeln!(output, "  %{prefix}_{value} = add i64 0, %v{value}").unwrap(),
    }
    Ok(())
}

/// Save each local with an SSA name unique to this suspension point.
/// A single function can contain several awaits or yields of the same locals.
fn emit_frame_save(
    output: &mut String,
    function: &Function,
    block_id: BlockId,
    owner: &str,
    setter: &str,
) {
    for local in &function.locals {
        let id = local.id;
        let raw = format!("%frame_local_{block_id}_{id}");
        writeln!(
            output,
            "  {raw} = load {}, ptr %local{id}, align {}",
            llvm_type(local.ty),
            llvm_align(local.ty)
        )
        .unwrap();
        let cast = match local.ty {
            CirType::Ptr | CirType::String | CirType::Object(_) | CirType::Function | CirType::Nullable(_) => "ptrtoint ptr",
            CirType::Double => "bitcast double",
            CirType::Bool => "zext i1",
            CirType::Char => "zext i32",
            CirType::Int | CirType::Void => "",
        };
        let value = if cast.is_empty() {
            raw
        } else {
            let bits = format!("%frame_bits_{block_id}_{id}");
            writeln!(output, "  {bits} = {cast} {raw} to i64").unwrap();
            bits
        };
        writeln!(output, "  call void @{setter}(ptr {owner}, i64 {id}, i64 {value})").unwrap();
    }
}

fn emit_terminator(
    output: &mut String,
    block: &BasicBlock,
    function: &Function,
    roots: &RootPlan,
) -> Result<(), CodegenError> {
    match &block.terminator {
        Terminator::GeneratorYield {
            value,
            resume_block,
        } => {
            emit_frame_save(output, function, block.id, "%arg0", "candle_rt_generator_set_slot");
            emit_map_slot(output, function, *value, "generator_yield")?;
            writeln!(output, "  %generator_yielded_{value} = call i1 @candle_rt_generator_yield(ptr %arg0, i64 %generator_yield_{value}, i1 {}, i64 {resume_block})", if is_gc_reference(value_type(function,*value)?) {"true"} else {"false"}).unwrap();
            emit_root_cleanup(output, function, roots);
            writeln!(output, "  ret i1 %generator_yielded_{value}").unwrap();
        }
        Terminator::AsyncSuspend {
            owner,
            awaited,
            resume_block,
        }
        | Terminator::StreamSuspend {
            owner,
            awaited,
            resume_block,
        } => {
            let setter = if function.generator_resume {
                "candle_rt_stream_set_slot"
            } else {
                "candle_rt_async_set_slot"
            };
            emit_frame_save(output, function, block.id, &format!("%v{owner}"), setter);
            writeln!(output, "  %async_suspended_{resume_block} = call i1 @{}(ptr %v{owner}, ptr %v{awaited}, i64 {resume_block})", if function.async_resume && function.generator_resume { "candle_rt_stream_suspend" } else { "candle_rt_async_suspend" }).unwrap();
            emit_root_cleanup(output, function, roots);
            writeln!(output, "  ret void").unwrap();
        }
        Terminator::AsyncComplete {
            owner,
            value,
            value_type,
        } => {
            if let Some(value) = value {
                emit_map_slot(output, function, *value, "async_complete")?;
                writeln!(output,"  %async_completed_{owner} = call i1 @candle_rt_future_complete(ptr %v{owner}, i64 %async_complete_{value}, i1 {})",if is_gc_reference(*value_type)||*value_type==CirType::Function{"true"}else{"false"}).unwrap();
            } else {
                writeln!(output,"  %async_completed_{owner} = call i1 @candle_rt_future_complete(ptr %v{owner}, i64 0, i1 false)").unwrap();
            }
            emit_root_cleanup(output, function, roots);
            writeln!(output, "  ret void").unwrap();
        }
        Terminator::StreamYield {
            owner,
            value,
            value_type,
            resume_block,
        } => {
            emit_frame_save(output, function, block.id, &format!("%v{owner}"), "candle_rt_stream_set_slot");
            emit_map_slot(output, function, *value, "stream_yield")?;
            writeln!(output,"  %stream_yielded_{value} = call i1 @candle_rt_stream_yield(ptr %v{owner}, i64 %stream_yield_{value}, i1 {}, i64 {resume_block})",if is_gc_reference(*value_type)||*value_type==CirType::Function{"true"}else{"false"}).unwrap();
            emit_root_cleanup(output, function, roots);
            writeln!(output, "  ret void").unwrap();
        }
        Terminator::StreamComplete { owner } => {
            writeln!(
                output,
                "  %stream_completed_{owner} = call i1 @candle_rt_stream_complete(ptr %v{owner})"
            )
            .unwrap();
            emit_root_cleanup(output, function, roots);
            writeln!(output, "  ret void").unwrap();
        }
        Terminator::StreamFail { owner, error } => {
            writeln!(output, "  %stream_failed_{owner}_{error} = call i1 @candle_rt_stream_fail(ptr %v{owner}, ptr %v{error})").unwrap();
            emit_root_cleanup(output, function, roots);
            writeln!(output, "  ret void").unwrap();
        }
        Terminator::AsyncFail { owner, error } => {
            writeln!(
                output,
                "  %async_failed_{owner}_{error} = call i1 @candle_rt_future_fail(ptr %v{owner}, ptr %v{error})"
            )
            .unwrap();
            emit_root_cleanup(output, function, roots);
            writeln!(output, "  ret void").unwrap();
        }
        Terminator::GeneratorComplete => {
            writeln!(output, "  call i1 @candle_rt_generator_complete(ptr %arg0)").unwrap();
            emit_root_cleanup(output, function, roots);
            writeln!(output, "  ret i1 false").unwrap();
        }
        Terminator::Return(Some(value)) => {
            emit_root_cleanup(output, function, roots);
            writeln!(
                output,
                "  ret {} %v{}",
                llvm_type(value_type(function, *value)?),
                value
            )
            .unwrap();
        }
        Terminator::Return(None) => {
            emit_root_cleanup(output, function, roots);
            writeln!(output, "  ret void").unwrap();
        }
        Terminator::Jump(target) => writeln!(output, "  br label %bb{target}").unwrap(),
        Terminator::Branch {
            condition,
            then_block,
            else_block,
        } => writeln!(
            output,
            "  br i1 %v{condition}, label %bb{then_block}, label %bb{else_block}"
        )
        .unwrap(),
        Terminator::ExceptionReturn => {
            emit_root_cleanup(output, function, roots);
            match function.return_type {
                CirType::Void => writeln!(output, "  ret void").unwrap(),
                CirType::Double => writeln!(output, "  ret double 0.0").unwrap(),
                CirType::Bool => writeln!(output, "  ret i1 false").unwrap(),
                CirType::Char => writeln!(output, "  ret i32 0").unwrap(),
                ty if is_gc_reference(ty) || ty == CirType::Function => {
                    writeln!(output, "  ret ptr null").unwrap()
                }
                _ => writeln!(output, "  ret i64 0").unwrap(),
            }
        }
        Terminator::Unreachable => writeln!(output, "  unreachable").unwrap(),
    }
    Ok(())
}

fn emit_root_cleanup(output: &mut String, function: &Function, roots: &RootPlan) {
    if roots.frame_size != 0 {
        debug_assert!(!roots.profiled);
        writeln!(output, "  call void @candle_rt_gc_remove_frame(ptr %root_frame, i64 {})", roots.frame_size).unwrap();
        return;
    }
    // Remove in reverse registration order. The runtime searches from the
    // back of the root vector, so a normal call/return takes one probe per root.
    if roots.locals {
        for local in function.locals.iter().rev().filter(|local| is_gc_reference(local.ty)) {
            writeln!(output, "  call void @candle_rt_gc_remove_root(ptr %local{})", local.id).unwrap();
        }
    }
    for (value, &rooted) in roots.values.iter().enumerate().rev() {
        if rooted {
            writeln!(output, "  call void @candle_rt_gc_remove_root(ptr %rootv{value})").unwrap();
        }
    }
    if roots.profiled {
        output.push_str("  call void @candle_dev_leave()\n");
    }
}
