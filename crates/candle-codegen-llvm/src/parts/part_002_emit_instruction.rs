fn emit_instruction(
    output: &mut String,
    instruction: &Instruction,
    function: &Function,
    signatures: &HashMap<&str, &Function>,
    strings: &HashMap<String, usize>,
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
            writeln!(output, "  %v{result} = call ptr @candle_rt_closure_new(ptr @{}, i64 0, i64 0)", llvm_symbol(native_function_name(target))).unwrap();
        }
        Instruction::ExceptionSet { value } => writeln!(output, "  call void @candle_rt_exception_set(ptr %v{value})").unwrap(),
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
            writeln!(output, "  %list_get_raw_{result} = call i64 @candle_rt_list_get(ptr %v{object}, i64 %v{index})").unwrap();
            match value_type(function, *result)? { ty if is_gc_reference(ty) => writeln!(output, "  %v{result} = inttoptr i64 %list_get_raw_{result} to ptr").unwrap(), CirType::Bool => writeln!(output, "  %v{result} = trunc i64 %list_get_raw_{result} to i1").unwrap(), CirType::Char => writeln!(output, "  %v{result} = trunc i64 %list_get_raw_{result} to i32").unwrap(), CirType::Double => writeln!(output, "  %v{result} = bitcast i64 %list_get_raw_{result} to double").unwrap(), _ => writeln!(output, "  %v{result} = add i64 0, %list_get_raw_{result}").unwrap() }
        }
        Instruction::ListSet { object, index, value } => {
            match value_type(function, *value)? { ty if is_gc_reference(ty) => { writeln!(output, "  %list_set_raw_{value} = ptrtoint ptr %v{value} to i64").unwrap(); writeln!(output, "  %list_set_ok_{value} = call i1 @candle_rt_list_set(ptr %v{object}, i64 %v{index}, i64 %list_set_raw_{value})").unwrap(); }, CirType::Bool => { writeln!(output, "  %list_set_raw_{value} = zext i1 %v{value} to i64").unwrap(); writeln!(output, "  %list_set_ok_{value} = call i1 @candle_rt_list_set(ptr %v{object}, i64 %v{index}, i64 %list_set_raw_{value})").unwrap(); }, CirType::Char => { writeln!(output, "  %list_set_raw_{value} = zext i32 %v{value} to i64").unwrap(); writeln!(output, "  %list_set_ok_{value} = call i1 @candle_rt_list_set(ptr %v{object}, i64 %v{index}, i64 %list_set_raw_{value})").unwrap(); }, CirType::Double => { writeln!(output, "  %list_set_raw_{value} = bitcast double %v{value} to i64").unwrap(); writeln!(output, "  %list_set_ok_{value} = call i1 @candle_rt_list_set(ptr %v{object}, i64 %v{index}, i64 %list_set_raw_{value})").unwrap(); }, _ => { writeln!(output, "  %list_set_ok_{value} = call i1 @candle_rt_list_set(ptr %v{object}, i64 %v{index}, i64 %v{value})").unwrap(); } }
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
        Instruction::ListLength { result, object } => writeln!(output, "  %v{result} = call i64 @candle_rt_list_length(ptr %v{object})").unwrap(),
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
            writeln!(
                output,
                "  %v{result} = load {}, ptr %local{}, align {}",
                llvm_type(ty),
                local,
                llvm_align(ty)
            )
            .unwrap();
        }
        Instruction::Store { local, value } => {
            let ty = local_type(function, *local)?;
            writeln!(
                output,
                "  store {} %v{}, ptr %local{}, align {}",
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
        Instruction::CheckedIntDivide { result, left, right } => writeln!(output, "  %v{result} = call i64 @candle_rt_int_divide(i64 %v{left}, i64 %v{right})").unwrap(),
        Instruction::CheckedIntRemainder { result, left, right } => writeln!(output, "  %v{result} = call i64 @candle_rt_int_remainder(i64 %v{left}, i64 %v{right})").unwrap(),
        Instruction::Phi { result, incoming } => {
            let ty = value_type(function, *result)?;
            write!(output, "  %v{result} = phi {} ", llvm_type(ty)).unwrap();
            for (index, (value, block)) in incoming.iter().enumerate() {
                if index > 0 {
                    output.push_str(", ");
                }
                write!(output, "[ %v{value}, %bb{block} ]").unwrap();
            }
            writeln!(output).unwrap();
        }
        Instruction::VirtualCall { result, object, candidates, return_type, parameter_types, arguments } => {
            writeln!(output, "  %virtual_type_{object} = call i64 @candle_rt_type_id(ptr %v{object})").unwrap();
            let join = format!("virtual_join_{}_{}", object, candidates.len());
            for (index, (type_id, target)) in candidates.iter().enumerate() {
                let label = format!("virtual_case_{}_{}", object, index);
                let next = format!("virtual_next_{}_{}", object, index);
                writeln!(output, "  %virtual_match_{object}_{index} = icmp eq i64 %virtual_type_{object}, {type_id}").unwrap();
                writeln!(output, "  br i1 %virtual_match_{object}_{index}, label %{label}, label %{next}").unwrap();
                writeln!(output, "{label}:").unwrap();
                if let Some(result) = result { write!(output, "  %virtual_result_{result}_{index} = ").unwrap(); } else { output.push_str("  "); }
                write!(output, "call {} @{}(", llvm_type(*return_type), llvm_symbol(native_function_name(target))).unwrap();
                for (arg_index, (argument, ty)) in arguments.iter().zip(parameter_types).enumerate() { if arg_index>0 { output.push_str(", "); } write!(output, "{} %v{}", llvm_type(*ty), argument).unwrap(); }
                writeln!(output, ")").unwrap();
                writeln!(output, "  br label %{join}").unwrap();
                writeln!(output, "{next}:").unwrap();
            }
            writeln!(output, "  unreachable").unwrap();
            writeln!(output, "{join}:").unwrap();
            if let Some(result) = result {
                write!(output, "  %v{result} = phi {} ", llvm_type(*return_type)).unwrap();
                for (index, _) in candidates.iter().enumerate() { if index>0 { output.push_str(", "); } write!(output, "[ %virtual_result_{result}_{index}, %virtual_case_{object}_{index} ]").unwrap(); }
                writeln!(output).unwrap();
            }
        }
        Instruction::CallIndirect { result, callee, return_type, parameter_types, arguments } => {
            writeln!(output, "  %closure_fn_{callee} = call ptr @candle_rt_closure_function(ptr %v{callee})").unwrap();
            if let Some(result) = result { write!(output, "  %v{result} = ").unwrap(); } else { output.push_str("  "); }
            write!(output, "call {} %closure_fn_{}(ptr %v{}", llvm_type(*return_type), callee, callee).unwrap();
            for (argument, ty) in arguments.iter().zip(parameter_types) { write!(output, ", {} %v{}", llvm_type(*ty), argument).unwrap(); }
            writeln!(output, ")").unwrap();
        }
        Instruction::ParallelRun { id, functions } => {
            let count = functions.len();
            writeln!(output, "  %parallel_tasks_{id} = alloca [{count} x ptr], align 8").unwrap();
            for (index, target) in functions.iter().enumerate() {
                writeln!(output, "  %parallel_task_slot_{id}_{index} = getelementptr inbounds [{count} x ptr], ptr %parallel_tasks_{id}, i64 0, i64 {index}").unwrap();
                writeln!(output, "  store ptr @{}, ptr %parallel_task_slot_{id}_{index}, align 8", llvm_symbol(native_function_name(target))).unwrap();
            }
            writeln!(output, "  %parallel_ok_{id} = call i1 @candle_rt_parallel_run(ptr %parallel_tasks_{id}, i64 {count})").unwrap();
            writeln!(output, "  br i1 %parallel_ok_{id}, label %parallel_continue_{id}, label %parallel_failed_{id}").unwrap();
            writeln!(output, "parallel_failed_{id}:").unwrap();
            writeln!(output, "  call void @candle_rt_parallel_abort()").unwrap();
            writeln!(output, "  unreachable").unwrap();
            writeln!(output, "parallel_continue_{id}:").unwrap();
        }
        Instruction::ParallelForRun { id, function: target, start, end, reduction_local, reduction } => {
            if let Some(local) = reduction_local {
                writeln!(output, "  %parallel_reduce_slot_{id} = alloca i64, align 8").unwrap();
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
        Instruction::ArrayMatmul { result, left, right } => {
            writeln!(output, "  %v{result} = call ptr @candle_array_matmul(ptr %v{left}, ptr %v{right})").unwrap();
        }
        Instruction::ArrayParallelMap { result, array, closure } => {
            writeln!(
                output,
                "  %v{result} = call ptr @candle_array_parallel_map_closure(ptr %v{array}, ptr %v{closure})"
            )
            .unwrap();
        }
        Instruction::ArrayParallelReduce { result, array, .. } => {
            // 简化：暂时返回第一个元素
            writeln!(output, "  %v{result} = call double @candle_array_get_flat(ptr %v{array}, i64 0)").unwrap();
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
            } else if matches!(callee.as_str(), "chr" | "ord" | "typeOf" | "isSubClass" | "identical" | "candle_rt_char_to_string" | "jsonGetInt" | "jsonGetString" | "now" | "sleep" | "getenv" | "mkdir" | "removePath" | "exit" | "mathSqrt" | "mathExp" | "mathLog" | "mathSin" | "mathCos" | "mathFloor" | "mathCeil" | "mathAbs" | "mathPow") {
                let runtime = match callee.as_str() { "chr" => "candle_rt_chr", "ord" => "candle_rt_ord", "typeOf" => "candle_rt_type_of", "isSubClass" => "candle_rt_is_subclass", "identical" => "candle_rt_identical", "candle_rt_char_to_string" => "candle_rt_char_to_string", "jsonGetInt" => "candle_ext_json_get_int", "jsonGetString" => "candle_ext_json_get_string", "now" => "candle_rt_now", "sleep" => "candle_rt_sleep", "getenv" => "candle_rt_getenv", "mkdir" => "candle_rt_mkdir", "removePath" => "candle_rt_remove", "exit" => "candle_rt_exit", "mathSqrt" => "candle_rt_math_sqrt", "mathExp" => "candle_rt_math_exp", "mathLog" => "candle_rt_math_log", "mathSin" => "candle_rt_math_sin", "mathCos" => "candle_rt_math_cos", "mathFloor" => "candle_rt_math_floor", "mathCeil" => "candle_rt_math_ceil", "mathAbs" => "candle_rt_math_abs", "mathPow" => "candle_rt_math_pow", _ => unreachable!() };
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
                    llvm_symbol(native_function_name(callee))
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
    // `**` and `~/` are lowered to runtime calls so that overflow / divide-by-zero
    // produce Candle exceptions instead of trapping the process.
    if matches!(operator, Power | FloorDivide) {
        let (symbol, ty) = if operand_type == CirType::Double {
            match operator {
                Power => ("candle_rt_double_pow", "double"),
                _ => ("candle_rt_double_floordiv", "double"),
            }
        } else {
            match operator {
                Power => ("candle_rt_int_pow", "i64"),
                _ => ("candle_rt_int_floordiv", "i64"),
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
        (_, Add) => "add i64",
        (_, Subtract) => "sub i64",
        (_, Multiply) => "mul i64",
        (_, Divide) => "sdiv i64",
        (_, Remainder) => "srem i64",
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
    writeln!(output, "  %v{result} = {instruction} %v{left}, %v{right}").unwrap();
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

fn emit_terminator(
    output: &mut String,
    terminator: &Terminator,
    function: &Function,
) -> Result<(), CodegenError> {
    match terminator {
        Terminator::GeneratorYield {
            value,
            resume_block,
        } => {
            for local in &function.locals {
                writeln!(
                    output,
                    "  %generator_save_raw_{} = load {}, ptr %local{}, align {}",
                    local.id,
                    llvm_type(local.ty),
                    local.id,
                    llvm_align(local.ty)
                )
                .unwrap();
                match local.ty {
                    ty if is_gc_reference(ty) || ty == CirType::Function => writeln!(
                        output,
                        "  %generator_save_slot_{} = ptrtoint ptr %generator_save_raw_{} to i64",
                        local.id, local.id
                    )
                    .unwrap(),
                    CirType::Double => writeln!(
                        output,
                        "  %generator_save_slot_{} = bitcast double %generator_save_raw_{} to i64",
                        local.id, local.id
                    )
                    .unwrap(),
                    CirType::Bool => writeln!(
                        output,
                        "  %generator_save_slot_{} = zext i1 %generator_save_raw_{} to i64",
                        local.id, local.id
                    )
                    .unwrap(),
                    CirType::Char => writeln!(
                        output,
                        "  %generator_save_slot_{} = zext i32 %generator_save_raw_{} to i64",
                        local.id, local.id
                    )
                    .unwrap(),
                    _ => writeln!(
                        output,
                        "  %generator_save_slot_{} = add i64 0, %generator_save_raw_{}",
                        local.id, local.id
                    )
                    .unwrap(),
                }
                writeln!(output, "  call void @candle_rt_generator_set_slot(ptr %arg0, i64 {}, i64 %generator_save_slot_{})", local.id, local.id).unwrap();
            }
            emit_map_slot(output, function, *value, "generator_yield")?;
            writeln!(output, "  %generator_yielded_{value} = call i1 @candle_rt_generator_yield(ptr %arg0, i64 %generator_yield_{value}, i1 {}, i64 {resume_block})", if is_gc_reference(value_type(function,*value)?) {"true"} else {"false"}).unwrap();
            emit_root_cleanup(output, function);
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
            // Persist all locals before yielding control to the scheduler.
            for local in &function.locals {
                writeln!(
                    output,
                    "  %async_save_{} = load {}, ptr %local{}, align {}",
                    local.id,
                    llvm_type(local.ty),
                    local.id,
                    llvm_align(local.ty)
                )
                .unwrap();
                match local.ty {
                    ty if is_gc_reference(ty) || ty == CirType::Function => writeln!(
                        output,
                        "  %async_save_raw_{} = ptrtoint ptr %async_save_{} to i64",
                        local.id, local.id
                    )
                    .unwrap(),
                    CirType::Double => writeln!(
                        output,
                        "  %async_save_raw_{} = bitcast double %async_save_{} to i64",
                        local.id, local.id
                    )
                    .unwrap(),
                    CirType::Bool => writeln!(
                        output,
                        "  %async_save_raw_{} = zext i1 %async_save_{} to i64",
                        local.id, local.id
                    )
                    .unwrap(),
                    CirType::Char => writeln!(
                        output,
                        "  %async_save_raw_{} = zext i32 %async_save_{} to i64",
                        local.id, local.id
                    )
                    .unwrap(),
                    _ => writeln!(
                        output,
                        "  %async_save_raw_{} = add i64 0, %async_save_{}",
                        local.id, local.id
                    )
                    .unwrap(),
                }
                writeln!(
                    output,
                    "  call void @{}(ptr %v{owner}, i64 {}, i64 %async_save_raw_{})",
                    if function.async_resume && function.generator_resume {
                        "candle_rt_stream_set_slot"
                    } else {
                        "candle_rt_async_set_slot"
                    },
                    local.id,
                    local.id
                )
                .unwrap();
            }
            writeln!(output, "  %async_suspended_{resume_block} = call i1 @{}(ptr %v{owner}, ptr %v{awaited}, i64 {resume_block})", if function.async_resume && function.generator_resume { "candle_rt_stream_suspend" } else { "candle_rt_async_suspend" }).unwrap();
            emit_root_cleanup(output, function);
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
            emit_root_cleanup(output, function);
            writeln!(output, "  ret void").unwrap();
        }
        Terminator::StreamYield {
            owner,
            value,
            value_type,
            resume_block,
        } => {
            for local in &function.locals {
                writeln!(
                    output,
                    "  %stream_save_{}_{} = load {}, ptr %local{}, align {}",
                    resume_block,
                    local.id,
                    llvm_type(local.ty),
                    local.id,
                    llvm_align(local.ty)
                )
                .unwrap();
                match local.ty {
                    ty if is_gc_reference(ty) || ty == CirType::Function => writeln!(
                        output,
                        "  %stream_save_raw_{}_{} = ptrtoint ptr %stream_save_{}_{} to i64",
                        resume_block, local.id, resume_block, local.id
                    )
                    .unwrap(),
                    CirType::Double => writeln!(
                        output,
                        "  %stream_save_raw_{}_{} = bitcast double %stream_save_{}_{} to i64",
                        resume_block, local.id, resume_block, local.id
                    )
                    .unwrap(),
                    CirType::Bool => writeln!(
                        output,
                        "  %stream_save_raw_{}_{} = zext i1 %stream_save_{}_{} to i64",
                        resume_block, local.id, resume_block, local.id
                    )
                    .unwrap(),
                    CirType::Char => writeln!(
                        output,
                        "  %stream_save_raw_{}_{} = zext i32 %stream_save_{}_{} to i64",
                        resume_block, local.id, resume_block, local.id
                    )
                    .unwrap(),
                    _ => writeln!(
                        output,
                        "  %stream_save_raw_{}_{} = add i64 0, %stream_save_{}_{}",
                        resume_block, local.id, resume_block, local.id
                    )
                    .unwrap(),
                }
                writeln!(output,"  call void @candle_rt_stream_set_slot(ptr %v{owner}, i64 {}, i64 %stream_save_raw_{}_{})",local.id,resume_block,local.id).unwrap();
            }
            emit_map_slot(output, function, *value, "stream_yield")?;
            writeln!(output,"  %stream_yielded_{value} = call i1 @candle_rt_stream_yield(ptr %v{owner}, i64 %stream_yield_{value}, i1 {}, i64 {resume_block})",if is_gc_reference(*value_type)||*value_type==CirType::Function{"true"}else{"false"}).unwrap();
            emit_root_cleanup(output, function);
            writeln!(output, "  ret void").unwrap();
        }
        Terminator::StreamComplete { owner } => {
            writeln!(
                output,
                "  %stream_completed_{owner} = call i1 @candle_rt_stream_complete(ptr %v{owner})"
            )
            .unwrap();
            emit_root_cleanup(output, function);
            writeln!(output, "  ret void").unwrap();
        }
        Terminator::StreamFail { owner, error } => {
            writeln!(output, "  %stream_failed_{owner}_{error} = call i1 @candle_rt_stream_fail(ptr %v{owner}, ptr %v{error})").unwrap();
            emit_root_cleanup(output, function);
            writeln!(output, "  ret void").unwrap();
        }
        Terminator::AsyncFail { owner, error } => {
            writeln!(
                output,
                "  %async_failed_{owner}_{error} = call i1 @candle_rt_future_fail(ptr %v{owner}, ptr %v{error})"
            )
            .unwrap();
            emit_root_cleanup(output, function);
            writeln!(output, "  ret void").unwrap();
        }
        Terminator::GeneratorComplete => {
            writeln!(output, "  call i1 @candle_rt_generator_complete(ptr %arg0)").unwrap();
            emit_root_cleanup(output, function);
            writeln!(output, "  ret i1 false").unwrap();
        }
        Terminator::Return(Some(value)) => {
            emit_root_cleanup(output, function);
            writeln!(
                output,
                "  ret {} %v{}",
                llvm_type(value_type(function, *value)?),
                value
            )
            .unwrap();
        }
        Terminator::Return(None) => {
            emit_root_cleanup(output, function);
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
            emit_root_cleanup(output, function);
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

fn instruction_result(instruction: &Instruction) -> Option<ValueId> {
    match instruction {
        Instruction::ExceptionHas { result }
        | Instruction::ExceptionTake { result }
        | Instruction::ExceptionMatches { result, .. }
        | Instruction::ConstInt { result, .. }
        | Instruction::ConstDouble { result, .. }
        | Instruction::ConstBool { result, .. }
        | Instruction::ConstChar { result, .. }
        | Instruction::ConstString { result, .. }
        | Instruction::ConstNull { result, .. }
        | Instruction::ConstFunction { result, .. }
        | Instruction::CellNew { result, .. }
        | Instruction::CellGet { result, .. }
        | Instruction::CellSet { result, .. }
        | Instruction::ClosureNew { result, .. }
        | Instruction::ClosureCaptureGet { result, .. }
        | Instruction::StringConcat { result, .. }
        | Instruction::StringLength { result, .. }
        | Instruction::StringCodePointAt { result, .. }
        | Instruction::StringSubstring { result, .. }
        | Instruction::StringContains { result, .. }
        | Instruction::StringStartsWith { result, .. }
        | Instruction::StringEndsWith { result, .. }
        | Instruction::StringIteratorNew { result, .. }
        | Instruction::StringIteratorMoveNext { result, .. }
        | Instruction::StringIteratorCurrent { result, .. }
        | Instruction::GeneratorNew { result, .. }
        | Instruction::AsyncFutureNew { result, .. }
        | Instruction::AsyncAwaitedValue { result, .. }
        | Instruction::StreamNew { result, .. }
        | Instruction::StreamRequestNext { result, .. }
        | Instruction::StreamCurrent { result, .. }
        | Instruction::GeneratorMoveNext { result, .. }
        | Instruction::GeneratorCurrent { result, .. }
        | Instruction::ObjectHash { result, .. }
        | Instruction::FutureDelayed { result, .. }
        | Instruction::HttpGet { result, .. }
        | Instruction::HttpGetResponse { result, .. }
        | Instruction::HttpPost { result, .. }
        | Instruction::HttpResponseStatus { result, .. }
        | Instruction::HttpResponseBody { result, .. }
        | Instruction::HttpResponseHeader { result, .. }
        | Instruction::FileOpen { result, .. }
        | Instruction::FileHandleRead { result, .. }
        | Instruction::FileHandleReadLine { result, .. }
        | Instruction::FileHandleReadLines { result, .. }
        | Instruction::FileHandleReadBytes { result, .. }
        | Instruction::FileHandleState { result, .. }
        | Instruction::FileHandleTell { result, .. }
        | Instruction::FileHandleSeek { result, .. }
        | Instruction::FileExists { result, .. }
        | Instruction::FileLength { result, .. }
        | Instruction::FileLastModified { result, .. }
        | Instruction::FileReadText { result, .. }
        | Instruction::ObjectRuntimeType { result, .. }
        | Instruction::TypeId { result, .. }
        | Instruction::TypeName { result, .. }
        | Instruction::TypeParent { result, .. }
        | Instruction::ListNew { result, .. }
        | Instruction::ListLength { result, .. }
        | Instruction::ListContains { result, .. }
        | Instruction::ListGet { result, .. }
        | Instruction::ListRemove { result, .. }
        | Instruction::ListIteratorNew { result, .. }
        | Instruction::ListIteratorMoveNext { result, .. }
        | Instruction::ListIteratorCurrent { result, .. }
        | Instruction::SetNew { result, .. }
        | Instruction::SetLength { result, .. }
        | Instruction::SetAdd { result, .. }
        | Instruction::SetContains { result, .. }
        | Instruction::SetRemove { result, .. }
        | Instruction::MapNew { result, .. }
        | Instruction::MapLength { result, .. }
        | Instruction::MapGet { result, .. }
        | Instruction::MapContainsKey { result, .. }
        | Instruction::MapRemove { result, .. }
        | Instruction::MapKeys { result, .. }
        | Instruction::MapValues { result, .. }
        | Instruction::SetToList { result, .. }
        | Instruction::ListDir { result, .. }
        | Instruction::Argv { result, .. }
        | Instruction::ObjectNew { result, .. }
        | Instruction::FieldGet { result, .. }
        | Instruction::Load { result, .. }
        | Instruction::StaticLoad { result, .. }
        | Instruction::IntToDouble { result, .. }
        | Instruction::IntToChar { result, .. }
        | Instruction::CharToInt { result, .. }
        | Instruction::BoxValue { result, .. }
        | Instruction::NullAssert { result, .. }
        | Instruction::TypeAssert { result, .. }
        | Instruction::Unary { result, .. }
        | Instruction::Binary { result, .. }
        | Instruction::CheckedIntDivide { result, .. }
        | Instruction::CheckedIntRemainder { result, .. }
        | Instruction::Phi { result, .. }
        | Instruction::AtomicIntNew { result, .. }
        | Instruction::AtomicIntLoad { result, .. }
        | Instruction::AtomicIntAdd { result, .. }
        | Instruction::AtomicIntCompareAndSwap { result, .. }
        | Instruction::ArrayAllocate { result, .. }
        | Instruction::ArrayFromBuffer { result, .. }
        | Instruction::ArrayGetFlat { result, .. }
        | Instruction::ArrayAdd { result, .. }
        | Instruction::ArraySub { result, .. }
        | Instruction::ArrayMul { result, .. }
        | Instruction::ArrayDiv { result, .. }
        | Instruction::ArraySum { result, .. }
        | Instruction::ArrayMax { result, .. }
        | Instruction::ArrayMin { result, .. }
        | Instruction::ArrayMatmul { result, .. }
        | Instruction::ArrayParallelMap { result, .. }
        | Instruction::ArrayParallelReduce { result, .. }
        | Instruction::ArrayView { result, .. }
        | Instruction::ArraySize { result, .. }
        | Instruction::ArrayNdim { result, .. }
        | Instruction::ArrayDtype { result, .. }
        | Instruction::ArrayShape { result, .. } => Some(*result),
        Instruction::Call { result, .. }
        | Instruction::CallIndirect { result, .. }
        | Instruction::VirtualCall { result, .. } => *result,
        Instruction::ExceptionSet { .. }
        | Instruction::GeneratorSetSlot { .. }
        | Instruction::StreamSetSlot { .. }
        | Instruction::StreamCancel { .. }
        | Instruction::AsyncSetSlot { .. }
        | Instruction::AsyncSchedule { .. }
        | Instruction::GeneratorClose { .. }
        | Instruction::FieldSet { .. }
        | Instruction::Store { .. }
        | Instruction::StaticStore { .. }
        | Instruction::ListAdd { .. }
        | Instruction::ListSet { .. }
        | Instruction::MapSet { .. }
        | Instruction::StdWrite { .. }
        | Instruction::FileWriteText { .. }
        | Instruction::FileDelete { .. }
        | Instruction::FileCopy { .. }
        | Instruction::FileRename { .. }
        | Instruction::FileHandleWrite { .. }
        | Instruction::FileHandleWriteBytes { .. }
        | Instruction::FileHandleFlush { .. }
        | Instruction::FileHandleClose { .. }
        | Instruction::FileHandleTruncate { .. }
        | Instruction::ParallelRun { .. }
        | Instruction::ParallelForRun { .. }
        | Instruction::AtomicIntStore { .. }
        | Instruction::ArraySetFlat { .. } => None,
    }
}

fn emit_root_cleanup(output: &mut String, function: &Function) {
    for (value, ty) in function.value_types.iter().copied().enumerate().rev() {
        if is_gc_reference(ty) {
            writeln!(
                output,
                "  call void @candle_rt_gc_remove_root(ptr %rootv{value})"
            )
            .unwrap();
        }
    }
    for local in function
        .locals
        .iter()
        .rev()
        .filter(|local| is_gc_reference(local.ty))
    {
        writeln!(
            output,
            "  call void @candle_rt_gc_remove_root(ptr %local{})",
            local.id
        )
        .unwrap();
    }
}

