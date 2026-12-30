//! Lower CIR operations whose semantics live in Candle's wasm32 runtime.
//!
//! A managed reference and a function-table index are both i32 on Wasm.
//! Fields, captured values, frame slots and collection elements use raw i64
//! words. Keep that conversion at the ABI boundary, including for doubles.
use super::*;

mod dispatch;
mod parallel;

enum Arg<'a> {
    Get(ValueId),
    Pack(ValueId),
    Word(u32),
    Flag(bool),
    Index(usize),
    Mask(u64),
    Callback(&'a str),
}

enum Output {
    Set(ValueId),
    Unpack(ValueId),
    Discard,
    Void,
}

use Arg::*;
use Output::*;

fn invoke(e: &mut Emitter<'_>, symbol: &str, args: &[Arg<'_>], out: Output) -> Result<(), String> {
    for arg in args {
        match *arg {
            Get(id) => e.get(id),
            Pack(id) => e.slot(id),
            Word(word) => e.i32(word as i32),
            Flag(flag) => e.i32(i32::from(flag)),
            Index(index) => e.i64(index as i64),
            Mask(mask) => e.i64(mask as i64),
            Callback(name) => e.ptr(name)?,
        }
    }
    e.call(symbol)?;
    match out {
        Set(id) => e.set(id),
        Unpack(id) => {
            e.from_slot(e.ty(id));
            e.set(id);
        }
        Discard => e.op(W::Drop),
        Void => {}
    }
    Ok(())
}

pub(super) fn emit(e: &mut Emitter<'_>, i: &I) -> Result<(), String> {
    use I::*;
    match *i {
        ExceptionSet { value } => invoke(e, "candle_rt_exception_set", &[Get(value)], Void),
        ExceptionHas { result } => invoke(e, "candle_rt_exception_has", &[], Set(result)),
        ExceptionTake { result } => invoke(e, "candle_rt_exception_take", &[], Set(result)),
        ExceptionMatches {
            result,
            value,
            expected_type,
        } => invoke(
            e,
            "candle_rt_exception_matches",
            &[Get(value), Word(expected_type)],
            Set(result),
        ),

        CellNew {
            result,
            value,
            value_type,
        } => invoke(
            e,
            "candle_rt_cell_new",
            &[Pack(value), Flag(is_ref(value_type))],
            Set(result),
        ),
        CellGet { result, cell } => invoke(e, "candle_rt_cell_get", &[Get(cell)], Unpack(result)),
        CellSet {
            result,
            cell,
            value,
        } => {
            invoke(e, "candle_rt_cell_set", &[Get(cell), Pack(value)], Void)?;
            e.get(value);
            e.set(result);
            Ok(())
        }
        ClosureNew {
            result,
            ref function,
            ref captures,
            reference_mask,
        } => {
            invoke(
                e,
                "candle_rt_closure_new",
                &[
                    Callback(function),
                    Index(captures.len()),
                    Mask(reference_mask),
                ],
                Set(result),
            )?;
            for (index, &value) in captures.iter().enumerate() {
                invoke(
                    e,
                    "candle_rt_closure_set",
                    &[Get(result), Index(index), Pack(value)],
                    Void,
                )?;
            }
            Ok(())
        }
        ClosureCaptureGet {
            result,
            closure,
            index,
        } => invoke(
            e,
            "candle_rt_closure_get",
            &[Get(closure), Index(index)],
            Unpack(result),
        ),
        VirtualCall { .. } | CallIndirect { .. } => dispatch::emit(e, i),
        ParallelRun { .. } | ParallelForRun { .. } | ParallelSignal { .. } => parallel::emit(e, i),

        StringConcat {
            result,
            left,
            right,
        } => invoke(
            e,
            "candle_rt_string_concat",
            &[Get(left), Get(right)],
            Set(result),
        ),
        StringLength { result, object } => {
            invoke(e, "candle_rt_string_length", &[Get(object)], Set(result))
        }
        StringCodePointAt {
            result,
            object,
            index,
        } => invoke(
            e,
            "candle_rt_string_code_point_at",
            &[Get(object), Get(index)],
            Set(result),
        ),
        StringSubstring {
            result,
            object,
            start,
            end,
        } => invoke(
            e,
            "candle_rt_string_substring",
            &[Get(object), Get(start), Get(end)],
            Set(result),
        ),
        StringContains {
            result,
            object,
            needle,
        } => invoke(
            e,
            "candle_rt_string_contains",
            &[Get(object), Get(needle)],
            Set(result),
        ),
        StringStartsWith {
            result,
            object,
            prefix,
        } => invoke(
            e,
            "candle_rt_string_starts_with",
            &[Get(object), Get(prefix)],
            Set(result),
        ),
        StringEndsWith {
            result,
            object,
            suffix,
        } => invoke(
            e,
            "candle_rt_string_ends_with",
            &[Get(object), Get(suffix)],
            Set(result),
        ),
        StringIteratorNew {
            result,
            type_id,
            string,
        } => invoke(
            e,
            "candle_rt_string_iterator_new",
            &[Word(type_id), Get(string)],
            Set(result),
        ),
        StringIteratorMoveNext { result, iterator } => invoke(
            e,
            "candle_rt_string_iterator_move_next",
            &[Get(iterator)],
            Set(result),
        ),
        StringIteratorCurrent { result, iterator } => invoke(
            e,
            "candle_rt_string_iterator_current",
            &[Get(iterator)],
            Unpack(result),
        ),

        GeneratorNew {
            result,
            type_id,
            ref resume_function,
            ref close_function,
            slot_count,
            reference_mask,
        }
        | StreamNew {
            result,
            type_id,
            ref resume_function,
            ref close_function,
            slot_count,
            reference_mask,
        } => {
            let name = if matches!(i, GeneratorNew { .. }) {
                "candle_rt_generator_new"
            } else {
                "candle_rt_stream_new"
            };
            invoke(
                e,
                name,
                &[
                    Word(type_id),
                    Callback(resume_function),
                    Callback(close_function),
                    Index(slot_count),
                    Mask(reference_mask),
                ],
                Set(result),
            )
        }
        AsyncFutureNew {
            result,
            type_id,
            ref resume_function,
            slot_count,
            reference_mask,
        } => invoke(
            e,
            "candle_rt_async_future_new",
            &[
                Word(type_id),
                Callback(resume_function),
                Index(slot_count),
                Mask(reference_mask),
            ],
            Set(result),
        ),
        GeneratorSetSlot {
            generator,
            index,
            value,
        } => invoke(
            e,
            "candle_rt_generator_set_slot",
            &[Get(generator), Index(index), Pack(value)],
            Void,
        ),
        AsyncSetSlot {
            future,
            index,
            value,
        } => invoke(
            e,
            "candle_rt_async_set_slot",
            &[Get(future), Index(index), Pack(value)],
            Void,
        ),
        StreamSetSlot {
            stream,
            index,
            value,
        } => invoke(
            e,
            "candle_rt_stream_set_slot",
            &[Get(stream), Index(index), Pack(value)],
            Void,
        ),
        AsyncSchedule { future } => invoke(e, "candle_rt_async_schedule", &[Get(future)], Discard),
        AsyncAwaitedValue { result, owner } => awaited_value(e, owner, result),
        StreamRequestNext {
            result,
            stream,
            future_type_id,
        } => invoke(
            e,
            "candle_rt_stream_request_next",
            &[Get(stream), Word(future_type_id)],
            Set(result),
        ),
        StreamCurrent { result, stream } => invoke(
            e,
            "candle_rt_stream_current",
            &[Get(stream)],
            Unpack(result),
        ),
        StreamCancel { stream } => invoke(e, "candle_rt_stream_cancel", &[Get(stream)], Discard),
        GeneratorMoveNext { result, generator } => invoke(
            e,
            "candle_rt_generator_move_next",
            &[Get(generator)],
            Set(result),
        ),
        GeneratorCurrent { result, generator } => invoke(
            e,
            "candle_rt_generator_current",
            &[Get(generator)],
            Unpack(result),
        ),
        GeneratorClose { generator } => {
            invoke(e, "candle_rt_generator_close", &[Get(generator)], Discard)
        }
        FutureDelayed {
            result,
            microseconds,
            future_type_id,
        } => invoke(
            e,
            "candle_rt_future_delayed",
            &[Word(future_type_id), Get(microseconds)],
            Set(result),
        ),

        ListNew {
            result,
            type_id,
            elements_are_references,
        } => invoke(
            e,
            "candle_rt_list_new",
            &[Word(type_id), Flag(elements_are_references)],
            Set(result),
        ),
        ListLength { result, object } => {
            invoke(e, "candle_rt_list_length", &[Get(object)], Set(result))
        }
        ListAdd { object, value } => {
            invoke(e, "candle_rt_list_add", &[Get(object), Pack(value)], Void)
        }
        ListContains {
            result,
            object,
            value,
        } => invoke(
            e,
            "candle_rt_list_contains",
            &[Get(object), Pack(value)],
            Set(result),
        ),
        ListGet {
            result,
            object,
            index,
        } => invoke(
            e,
            "candle_rt_list_get",
            &[Get(object), Get(index)],
            Unpack(result),
        ),
        ListSet {
            object,
            index,
            value,
        } => invoke(
            e,
            "candle_rt_list_set",
            &[Get(object), Get(index), Pack(value)],
            Discard,
        ),
        ListRemove {
            result,
            object,
            value,
        } => invoke(
            e,
            "candle_rt_list_remove",
            &[Get(object), Pack(value)],
            Set(result),
        ),
        ListIteratorNew {
            result,
            type_id,
            list,
        } => invoke(
            e,
            "candle_rt_list_iterator_new",
            &[Word(type_id), Get(list)],
            Set(result),
        ),
        ListIteratorMoveNext { result, iterator } => invoke(
            e,
            "candle_rt_list_iterator_move_next",
            &[Get(iterator)],
            Set(result),
        ),
        ListIteratorCurrent { result, iterator } => invoke(
            e,
            "candle_rt_list_iterator_current",
            &[Get(iterator)],
            Unpack(result),
        ),
        SetNew {
            result,
            type_id,
            elements_are_references,
        } => invoke(
            e,
            "candle_rt_set_new",
            &[Word(type_id), Flag(elements_are_references)],
            Set(result),
        ),
        SetLength { result, object } => {
            invoke(e, "candle_rt_set_length", &[Get(object)], Set(result))
        }
        SetAdd {
            result,
            object,
            value,
        } => invoke(
            e,
            "candle_rt_set_add",
            &[Get(object), Pack(value)],
            Set(result),
        ),
        SetContains {
            result,
            object,
            value,
        } => invoke(
            e,
            "candle_rt_set_contains",
            &[Get(object), Pack(value)],
            Set(result),
        ),
        SetRemove {
            result,
            object,
            value,
        } => invoke(
            e,
            "candle_rt_set_remove",
            &[Get(object), Pack(value)],
            Set(result),
        ),
        SetToList {
            result,
            type_id,
            object,
        } => invoke(
            e,
            "candle_rt_set_to_list",
            &[Word(type_id), Get(object)],
            Set(result),
        ),
        MapNew {
            result,
            type_id,
            keys_are_references,
            values_are_references,
        } => invoke(
            e,
            "candle_rt_map_new",
            &[
                Word(type_id),
                Flag(keys_are_references),
                Flag(values_are_references),
            ],
            Set(result),
        ),
        MapLength { result, object } => {
            invoke(e, "candle_rt_map_length", &[Get(object)], Set(result))
        }
        MapGet {
            result,
            object,
            key,
        } => invoke(
            e,
            "candle_rt_map_get",
            &[Get(object), Pack(key)],
            Unpack(result),
        ),
        MapSet { object, key, value } => invoke(
            e,
            "candle_rt_map_set",
            &[Get(object), Pack(key), Pack(value)],
            Void,
        ),
        MapContainsKey {
            result,
            object,
            key,
        } => invoke(
            e,
            "candle_rt_map_contains_key",
            &[Get(object), Pack(key)],
            Set(result),
        ),
        MapRemove {
            result,
            object,
            key,
        } => invoke(
            e,
            "candle_rt_map_remove",
            &[Get(object), Pack(key)],
            Set(result),
        ),
        MapKeys {
            result,
            type_id,
            object,
        } => invoke(
            e,
            "candle_rt_map_keys",
            &[Word(type_id), Get(object)],
            Set(result),
        ),
        MapValues {
            result,
            type_id,
            object,
        } => invoke(
            e,
            "candle_rt_map_values",
            &[Word(type_id), Get(object)],
            Set(result),
        ),

        ObjectHash { result, object } => {
            invoke(e, "candle_rt_object_hash", &[Get(object)], Set(result))
        }
        ObjectRuntimeType { result, object } => {
            invoke(e, "candle_rt_type_of", &[Get(object)], Set(result))
        }
        TypeId { result, object } => invoke(e, "candle_rt_type_id", &[Get(object)], Set(result)),
        TypeName { result, object } => {
            invoke(e, "candle_rt_type_name", &[Get(object)], Set(result))
        }
        TypeParent { result, object } => invoke(
            e,
            "candle_rt_type_parent_object",
            &[Get(object)],
            Set(result),
        ),
        ObjectNew {
            result,
            type_id,
            field_count,
            reference_mask,
        } => invoke(
            e,
            "candle_rt_object_new",
            &[Word(type_id), Index(field_count), Mask(reference_mask)],
            Set(result),
        ),
        FieldGet {
            result,
            object,
            index,
        } => {
            let (name, out) = match e.ty(result) {
                T::Double => ("candle_rt_object_get_f64", Set(result)),
                ty if is_ref(ty) => ("candle_rt_object_get_ref", Set(result)),
                _ => ("candle_rt_object_get_i64", Unpack(result)),
            };
            invoke(e, name, &[Get(object), Index(index)], out)
        }
        FieldSet {
            object,
            index,
            value,
        } => {
            let (name, arg) = match e.ty(value) {
                T::Double => ("candle_rt_object_set_f64", Get(value)),
                ty if is_ref(ty) => ("candle_rt_object_set_ref", Get(value)),
                _ => ("candle_rt_object_set_i64", Pack(value)),
            };
            invoke(e, name, &[Get(object), Index(index), arg], Void)
        }
        BoxValue {
            result,
            operand,
            source_type,
        } => {
            let name = match source_type {
                T::Int => "candle_rt_box_int",
                T::Double => "candle_rt_box_double",
                T::Bool => "candle_rt_box_bool",
                T::Char => "candle_rt_box_char",
                _ => return Err(format!("invalid boxing operand {source_type:?}")),
            };
            invoke(e, name, &[Get(operand)], Set(result))
        }
        NullAssert { result, operand } => {
            invoke(e, "candle_rt_null_assert", &[Get(operand)], Set(result))
        }
        TypeAssert {
            result,
            operand,
            target_type,
        } => {
            let name = match target_type {
                T::Int => "candle_rt_unbox_int",
                T::Double => "candle_rt_unbox_double",
                T::Bool => "candle_rt_unbox_bool",
                T::Char => "candle_rt_unbox_char",
                T::String | T::Object(_) => {
                    let id = if let T::Object(id) = target_type {
                        id
                    } else {
                        1
                    };
                    return invoke(
                        e,
                        "candle_rt_assert_ref",
                        &[Get(operand), Word(id)],
                        Set(result),
                    );
                }
                _ => return Err(format!("invalid type assertion target {target_type:?}")),
            };
            invoke(e, name, &[Get(operand)], Set(result))
        }

        AtomicIntNew { result, initial } => {
            invoke(e, "candle_rt_atomic_int_new", &[Get(initial)], Set(result))
        }
        AtomicIntLoad { result, object } => {
            invoke(e, "candle_rt_atomic_int_load", &[Get(object)], Set(result))
        }
        AtomicIntStore { object, value } => invoke(
            e,
            "candle_rt_atomic_int_store",
            &[Get(object), Get(value)],
            Void,
        ),
        AtomicIntAdd {
            result,
            object,
            delta,
        } => invoke(
            e,
            "candle_rt_atomic_int_add",
            &[Get(object), Get(delta)],
            Set(result),
        ),
        AtomicIntCompareAndSwap {
            result,
            object,
            expected,
            desired,
        } => invoke(
            e,
            "candle_rt_atomic_int_compare_and_swap",
            &[Get(object), Get(expected), Get(desired)],
            Set(result),
        ),

        ArrayAllocate {
            result,
            shape,
            dtype,
            ..
        } => invoke(
            e,
            "candle_array_allocate",
            &[Get(shape), Word(dtype.into())],
            Set(result),
        ),
        ArrayFromBuffer {
            result,
            data,
            shape,
            ..
        } => invoke(
            e,
            "candle_array_from_buffer",
            &[Get(data), Get(shape)],
            Set(result),
        ),
        ArrayGetFlat {
            result,
            array,
            index,
        } => invoke(
            e,
            "candle_array_get_flat",
            &[Get(array), Get(index)],
            Set(result),
        ),
        ArraySetFlat {
            array,
            index,
            value,
        } => invoke(
            e,
            "candle_array_set_flat",
            &[Get(array), Get(index), Get(value)],
            Void,
        ),
        ArrayAdd {
            result,
            left,
            right,
        } => invoke(e, "candle_array_add", &[Get(left), Get(right)], Set(result)),
        ArraySub {
            result,
            left,
            right,
        } => invoke(e, "candle_array_sub", &[Get(left), Get(right)], Set(result)),
        ArrayMul {
            result,
            left,
            right,
        } => invoke(e, "candle_array_mul", &[Get(left), Get(right)], Set(result)),
        ArrayDiv {
            result,
            left,
            right,
        } => invoke(e, "candle_array_div", &[Get(left), Get(right)], Set(result)),
        ArraySum { result, array } => invoke(e, "candle_array_sum", &[Get(array)], Set(result)),
        ArrayMin { result, array } => invoke(e, "candle_array_min", &[Get(array)], Set(result)),
        ArrayMax { result, array } => invoke(e, "candle_array_max", &[Get(array)], Set(result)),
        ArraySolve { result, left, right } => invoke(
            e, "candle_array_solve", &[Get(left), Get(right)], Set(result),
        ),
        ArrayFastMatmul { result, left, right } | ArrayMatmul {
            result,
            left,
            right,
        } => invoke(
            e,
            "candle_array_matmul",
            &[Get(left), Get(right)],
            Set(result),
        ),
        ArrayDot {
            result,
            left,
            right,
        } => invoke(e, "candle_array_dot", &[Get(left), Get(right)], Set(result)),
        ArrayConvolve {
            result,
            array,
            kernel,
            mode,
        } => invoke(
            e,
            "candle_array_convolve",
            &[Get(array), Get(kernel), Get(mode)],
            Set(result),
        ),
        ArraySquaredDeviations {
            result,
            array,
            mean,
        } => invoke(
            e,
            "candle_array_squared_deviations",
            &[Get(array), Get(mean)],
            Set(result),
        ),
        ArrayTranspose { result, array } => {
            invoke(e, "candle_array_transpose", &[Get(array)], Set(result))
        }
        ArrayFill {
            result,
            array,
            value,
        } => invoke(
            e,
            "candle_array_fill",
            &[Get(array), Get(value)],
            Set(result),
        ),
        ArrayIota {
            result,
            array,
            start,
            step,
        } => invoke(
            e,
            "candle_array_iota",
            &[Get(array), Get(start), Get(step)],
            Set(result),
        ),
        ArrayCopy { result, array } => invoke(e, "candle_array_copy", &[Get(array)], Set(result)),
        ArrayParallelMap {
            result,
            array,
            closure,
        } => invoke(
            e,
            "candle_array_parallel_map_closure",
            &[Get(array), Get(closure)],
            Set(result),
        ),
        ArrayParallelReduce {
            result,
            array,
            closure,
            initial,
        } => invoke(
            e,
            "candle_array_parallel_reduce_closure",
            &[Get(array), Get(closure), Get(initial)],
            Set(result),
        ),
        ArrayView {
            result,
            array,
            new_shape,
            strides,
            offset,
        } => invoke(
            e,
            "candle_array_view",
            &[Get(array), Get(new_shape), Get(strides), Get(offset)],
            Set(result),
        ),
        ArraySize { result, array } => invoke(e, "candle_array_size", &[Get(array)], Set(result)),
        ArrayNdim { result, array } => invoke(e, "candle_array_ndim", &[Get(array)], Set(result)),
        ArrayDtype { result, array } => invoke(e, "candle_array_dtype", &[Get(array)], Set(result)),
        ArrayShape {
            result,
            array,
            list_type_id,
        } => invoke(
            e,
            "candle_array_shape",
            &[Get(array), Word(list_type_id)],
            Set(result),
        ),

        StdWrite {
            value,
            stderr,
            newline,
        } => {
            let name = if stderr {
                "candle_rt_stderr_write"
            } else {
                "candle_rt_stdout_write"
            };
            invoke(e, name, &[Get(value), Flag(newline)], Void)
        }

        // A host can provide these using the same ABI. Missing capabilities
        // are diagnosed by symbol resolution and never silently stubbed.
        Argv {
            result,
            list_type_id,
        } => invoke(e, "candle_rt_argv", &[Word(list_type_id)], Set(result)),
        ListDir {
            result,
            path,
            list_type_id,
        } => invoke(
            e,
            "candle_rt_list_dir",
            &[Get(path), Word(list_type_id)],
            Set(result),
        ),
        FileExists { result, path } => {
            invoke(e, "candle_rt_file_exists", &[Get(path)], Set(result))
        }
        FileLength { result, path } => {
            invoke(e, "candle_rt_file_length", &[Get(path)], Set(result))
        }
        FileLastModified { result, path } => {
            invoke(e, "candle_rt_file_last_modified", &[Get(path)], Set(result))
        }
        FileCopy { path, destination } => invoke(
            e,
            "candle_rt_file_copy",
            &[Get(path), Get(destination)],
            Void,
        ),
        FileRename { path, destination } => invoke(
            e,
            "candle_rt_file_rename",
            &[Get(path), Get(destination)],
            Void,
        ),
        FileReadText { result, path } => {
            invoke(e, "candle_rt_file_read_text", &[Get(path)], Set(result))
        }
        FileWriteText {
            path,
            value,
            append,
        } => invoke(
            e,
            "candle_rt_file_write_text",
            &[Get(path), Get(value), Flag(append)],
            Void,
        ),
        FileDelete { path } => invoke(e, "candle_rt_file_delete", &[Get(path)], Void),
        FileOpen {
            result,
            path,
            mode,
            content_type,
            encoding,
        } => invoke(
            e,
            "candle_rt_file_open",
            &[Get(path), Get(mode), Get(content_type), Get(encoding)],
            Set(result),
        ),
        FileHandleRead { result, handle } => {
            invoke(e, "candle_rt_file_read", &[Get(handle)], Set(result))
        }
        FileHandleReadLine { result, handle } => {
            invoke(e, "candle_rt_file_read_line", &[Get(handle)], Set(result))
        }
        FileHandleReadLines {
            result,
            handle,
            list_type_id,
        } => invoke(
            e,
            "candle_rt_file_read_lines",
            &[Get(handle), Word(list_type_id)],
            Set(result),
        ),
        FileHandleReadBytes {
            result,
            handle,
            count,
            list_type_id,
        } => invoke(
            e,
            "candle_rt_file_read_bytes",
            &[Get(handle), Get(count), Word(list_type_id)],
            Set(result),
        ),
        FileHandleWriteBytes { handle, bytes } => invoke(
            e,
            "candle_rt_file_write_bytes",
            &[Get(handle), Get(bytes)],
            Void,
        ),
        FileHandleWrite {
            handle,
            value,
            newline,
        } => invoke(
            e,
            "candle_rt_file_write",
            &[Get(handle), Get(value), Flag(newline)],
            Void,
        ),
        FileHandleFlush { handle } => invoke(e, "candle_rt_file_flush", &[Get(handle)], Void),
        FileHandleClose { handle } => invoke(e, "candle_rt_file_close", &[Get(handle)], Void),
        FileHandleState {
            result,
            handle,
            kind,
        } => {
            let name = match kind {
                0 => "candle_rt_file_closed",
                1 => "candle_rt_file_readable",
                2 => "candle_rt_file_writable",
                3 => "candle_rt_file_seekable",
                _ => return Err(format!("invalid file state kind {kind}")),
            };
            invoke(e, name, &[Get(handle)], Set(result))
        }
        FileHandleTell { result, handle } => {
            invoke(e, "candle_rt_file_tell", &[Get(handle)], Set(result))
        }
        FileHandleSeek {
            result,
            handle,
            offset,
            origin,
        } => invoke(
            e,
            "candle_rt_file_seek",
            &[Get(handle), Get(offset), Get(origin)],
            Set(result),
        ),
        FileHandleTruncate { handle, length } => invoke(
            e,
            "candle_rt_file_truncate",
            &[Get(handle), Get(length)],
            Void,
        ),

        HttpGet {
            result,
            url,
            future_type_id,
        } => invoke(
            e,
            "candle_rt_http_get_future",
            &[Get(url), Word(future_type_id)],
            Set(result),
        ),
        HttpGetResponse {
            result,
            url,
            future_type_id,
        } => invoke(
            e,
            "candle_rt_http_get_response_future",
            &[Get(url), Word(future_type_id)],
            Set(result),
        ),
        HttpPost {
            result,
            url,
            body,
            content_type,
            future_type_id,
        } => invoke(
            e,
            "candle_rt_http_post_response_future",
            &[Get(url), Get(body), Get(content_type), Word(future_type_id)],
            Set(result),
        ),
        HttpResponseStatus { result, response } => invoke(
            e,
            "candle_rt_http_response_status",
            &[Get(response)],
            Set(result),
        ),
        HttpResponseBody { result, response } => invoke(
            e,
            "candle_rt_http_response_body",
            &[Get(response)],
            Set(result),
        ),
        HttpResponseHeader {
            result,
            response,
            name,
        } => invoke(
            e,
            "candle_rt_http_response_header",
            &[Get(response), Get(name)],
            Set(result),
        ),
        _ => Err(format!("unexpected Wasm runtime instruction {i:?}")),
    }
}

fn awaited_value(e: &mut Emitter<'_>, owner: ValueId, result: ValueId) -> Result<(), String> {
    // Keep the future reachable via the frame while inspecting its status.
    // The following CIR ExceptionHas decides whether to run a local catch,
    // unwind through finally, or complete the caller's future with an error.
    let future = e.temp(V::I32);
    e.get(owner);
    e.call(if e.f.generator_resume && e.f.async_resume {
        "candle_rt_stream_awaited"
    } else {
        "candle_rt_async_awaited"
    })?;
    e.op(W::LocalTee(future));
    e.call("candle_rt_future_state")?;
    e.i64(2);
    e.op(W::I64Eq);
    e.op(W::If(wasm_encoder::BlockType::Empty));
    e.op(W::LocalGet(future));
    e.call("candle_rt_future_error")?;
    e.call("candle_rt_exception_set")?;
    e.op(W::End);
    e.op(W::LocalGet(future));
    e.call("candle_rt_future_value")?;
    e.from_slot(e.ty(result));
    e.set(result);
    Ok(())
}
