use std::{collections::{HashMap, HashSet}, fmt::Write};

use candle_ast::{BinaryOperator, UnaryOperator};
use candle_cir::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodegenError {
    pub message: String,
}

pub fn emit_llvm(module: &Module, module_name: &str) -> Result<String, CodegenError> {
    emit_module(module, module_name, "", None, None, None, false)
}

/// A native executable has one complete, linked Candle module. Its entry point
/// is the only definition called by name outside the module. Internal linkage
/// lets LLVM prune unused Prelude functions and specialize direct calls. The
/// ordinary IR emitter retains external linkage for standalone consumers.
pub fn emit_executable_llvm(module: &Module, module_name: &str) -> Result<String, CodegenError> {
    emit_module(module, module_name, "internal ", None, None, None, false)
}

#[derive(Clone, Copy)]
pub enum ProbeMode<'a> {
    Calls,
    Timeline,
    Focus(&'a str),
}

/// Native profiling is a separate artifact. A timeline-only build keeps the
/// scheduler and GC probes without putting timers in individual functions.
pub fn emit_profile_llvm(module: &Module, name: &str, mode: ProbeMode<'_>) -> Result<String, CodegenError> {
    emit_module(module, name, "internal ", None, Some(mode), None, false)
}

pub fn emit_native_llvm(module: &Module, name: &str, release: bool, profile: Option<ProbeMode<'_>>, triple: Option<&str>) -> Result<String, CodegenError> {
    let linkage = if release || profile.is_some() { "internal " } else { "" };
    emit_module(module, name, linkage, None, profile, triple, false)
}

/// Native Release linked with the matching plain runtime. The separately
/// distributed profiling and WebAssembly host libraries use opaque handles.
pub fn emit_native_release_llvm(module: &Module, name: &str, triple: Option<&str>) -> Result<String, CodegenError> {
    emit_module(module, name, "internal ", None, None, triple, true)
}

fn emit_module(module: &Module, module_name: &str, linkage: &str, wasm_exports: Option<&[String]>, profile: Option<ProbeMode<'_>>, triple: Option<&str>, matching_runtime: bool) -> Result<String, CodegenError> {
    let signatures: HashMap<_, _> = module
        .functions
        .iter()
        .map(|function| (function.name.as_str(), function))
        .collect();
    let strings = collect_strings(module);
    let mut output = String::new();
    writeln!(
        output,
        "; ModuleID = '{}'-candle",
        module_name.replace('\'', "_")
    )
    .unwrap();
    writeln!(
        output,
        "source_filename = \"{}\"",
        escape_llvm_name(module_name)
    )
    .unwrap();
    if let Some(target) = triple {
        writeln!(output, "target triple = \"{}\"", escape_llvm_name(target)).unwrap();
    }
    writeln!(output).unwrap();
    writeln!(output, "declare void @candle_rt_stdout_write(ptr, i1)").unwrap();
    writeln!(output, "declare void @candle_rt_stderr_write(ptr, i1)").unwrap();
    writeln!(output, "declare ptr @candle_rt_stdin_read_line()").unwrap();
    writeln!(
        output,
        "declare ptr @candle_rt_file_open(ptr, i64, i64, i64)"
    )
    .unwrap();
    writeln!(output, "declare i1 @candle_rt_file_closed(ptr)").unwrap();
    writeln!(output, "declare i1 @candle_rt_file_readable(ptr)").unwrap();
    writeln!(output, "declare i1 @candle_rt_file_writable(ptr)").unwrap();
    writeln!(output, "declare i1 @candle_rt_file_seekable(ptr)").unwrap();
    writeln!(output, "declare ptr @candle_rt_file_read(ptr)").unwrap();
    writeln!(output, "declare ptr @candle_rt_file_read_line(ptr)").unwrap();
    writeln!(output, "declare ptr @candle_rt_file_read_lines(ptr, i32)").unwrap();
    writeln!(
        output,
        "declare ptr @candle_rt_file_read_bytes(ptr, i64, i32)"
    )
    .unwrap();
    writeln!(output, "declare void @candle_rt_file_write_bytes(ptr, ptr)").unwrap();
    writeln!(output, "declare void @candle_rt_file_write(ptr, ptr, i1)").unwrap();
    writeln!(output, "declare void @candle_rt_file_flush(ptr)").unwrap();
    writeln!(output, "declare void @candle_rt_file_close(ptr)").unwrap();
    writeln!(output, "declare i64 @candle_rt_file_tell(ptr)").unwrap();
    writeln!(output, "declare i64 @candle_rt_file_seek(ptr, i64, i64)").unwrap();
    writeln!(output, "declare void @candle_rt_file_truncate(ptr, i64)").unwrap();
    writeln!(output, "declare i1 @candle_rt_file_exists(ptr)").unwrap();
    writeln!(output, "declare i64 @candle_rt_file_length(ptr)").unwrap();
    writeln!(output, "declare i64 @candle_rt_file_last_modified(ptr)").unwrap();
    writeln!(output, "declare void @candle_rt_file_copy(ptr, ptr)").unwrap();
    writeln!(output, "declare void @candle_rt_file_rename(ptr, ptr)").unwrap();
    writeln!(output, "declare ptr @candle_rt_file_read_text(ptr)").unwrap();
    writeln!(output, "declare i64 @candle_ext_json_get_int(ptr, ptr)").unwrap();
    // Standard library primitives (candle-stdlib): one `declare` per table
    // entry, generated from the shared table so a new primitive only needs a
    // row there.
    use candle_stdlib::primitives::Param;
    for entry in candle_stdlib::primitives::PRIMITIVES {
        let mut signature = String::new();
        for (index, param) in entry.params.iter().enumerate() {
            if index > 0 {
                signature.push_str(", ");
            }
            signature.push_str(match param {
                Param::Int => "i64",
                Param::Double => "double",
                Param::Bool => "i1",
                Param::Char => "i32",
                Param::IntTask
                | Param::IntPairTask
                | Param::IntMapper
                | Param::IntReducer
                | Param::DoubleMapper
                | Param::DoubleReducer
                | Param::StringList
                | Param::DoubleList
                | Param::IntList
                | Param::String
                | Param::Any => "ptr",
            });
        }
        if matches!(entry.ret, candle_stdlib::primitives::Ret::StringList | candle_stdlib::primitives::Ret::IntList | candle_stdlib::primitives::Ret::DoubleList) {
            if !signature.is_empty() {
                signature.push_str(", ");
            }
            signature.push_str("i32");
        }
        let ret = match entry.ret {
            candle_stdlib::primitives::Ret::Void => "void",
            candle_stdlib::primitives::Ret::Int => "i64",
            candle_stdlib::primitives::Ret::Double => "double",
            candle_stdlib::primitives::Ret::Bool => "i1",
            candle_stdlib::primitives::Ret::Char => "i32",
            candle_stdlib::primitives::Ret::HttpResponse => "ptr",
            candle_stdlib::primitives::Ret::String
            | candle_stdlib::primitives::Ret::StringList
            | candle_stdlib::primitives::Ret::IntList
            | candle_stdlib::primitives::Ret::DoubleList => "ptr",
        };
        writeln!(output, "declare {ret} @{}({signature})", entry.symbol).unwrap();
    }
    writeln!(output, "declare ptr @candle_ext_json_get_string(ptr, ptr)").unwrap();
    writeln!(
        output,
        "declare void @candle_rt_file_write_text(ptr, ptr, i1)"
    )
    .unwrap();
    writeln!(output, "declare void @candle_rt_file_delete(ptr)").unwrap();
    writeln!(output, "declare ptr @candle_rt_future_delayed(i32, i64)").unwrap();
    writeln!(output, "declare ptr @candle_rt_http_get_future(ptr, i32)").unwrap();
    writeln!(
        output,
        "declare ptr @candle_rt_http_get_response_future(ptr, i32)"
    )
    .unwrap();
    writeln!(output, "declare i64 @candle_rt_http_response_status(ptr)").unwrap();
    writeln!(output, "declare ptr @candle_rt_http_response_body(ptr)").unwrap();
    writeln!(
        output,
        "declare ptr @candle_rt_http_response_header(ptr, ptr)"
    )
    .unwrap();
    writeln!(output, "declare void @candle_rt_print_int(i64)").unwrap();
    writeln!(output, "declare void @candle_rt_print_bool(i1)").unwrap();
    writeln!(output, "declare void @candle_rt_print_double(double)").unwrap();
    writeln!(output, "declare void @candle_rt_print_char(i32)").unwrap();
    writeln!(output, "declare i32 @candle_rt_chr(i64)").unwrap();
    writeln!(output, "declare i64 @candle_rt_now()").unwrap();
    writeln!(output, "declare double @candle_rt_math_sqrt(double)").unwrap();
    writeln!(output, "declare double @candle_rt_math_exp(double)").unwrap();
    writeln!(output, "declare double @candle_rt_math_log(double)").unwrap();
    writeln!(output, "declare double @candle_rt_math_sin(double)").unwrap();
    writeln!(output, "declare double @candle_rt_math_cos(double)").unwrap();
    writeln!(output, "declare double @candle_rt_math_floor(double)").unwrap();
    writeln!(output, "declare double @candle_rt_math_ceil(double)").unwrap();
    writeln!(output, "declare double @candle_rt_math_abs(double)").unwrap();
    for intrinsic in ["sqrt", "fabs", "floor", "ceil"] {
        writeln!(output, "declare double @llvm.{intrinsic}.f64(double)").unwrap();
    }
    writeln!(output, "declare double @candle_rt_math_pow(double, double)").unwrap();
    writeln!(output, "declare void @candle_rt_sleep(i64)").unwrap();
    writeln!(output, "declare ptr @candle_rt_getenv(ptr)").unwrap();
    writeln!(output, "declare i1 @candle_rt_mkdir(ptr)").unwrap();
    writeln!(output, "declare i1 @candle_rt_remove(ptr)").unwrap();
    writeln!(output, "declare void @candle_rt_exit(i64)").unwrap();
    writeln!(output, "declare ptr @candle_rt_list_dir(ptr, i32)").unwrap();
    writeln!(output, "declare ptr @candle_rt_argv(i32)").unwrap();
    writeln!(output, "declare void @candle_rt_unimplemented()").unwrap();
    writeln!(output, "declare ptr @candle_rt_char_to_string(i32)").unwrap();
    writeln!(output, "declare ptr @candle_rt_int_to_string(i64)").unwrap();
    writeln!(output, "declare ptr @candle_rt_bool_to_string(i1)").unwrap();
    writeln!(output, "declare ptr @candle_rt_double_to_string(double)").unwrap();
    writeln!(output, "declare i64 @candle_rt_ord(i32)").unwrap();
    writeln!(output, "declare i64 @candle_rt_int_divide(i64, i64)").unwrap();
    writeln!(output, "declare i64 @candle_rt_int_remainder(i64, i64)").unwrap();
    writeln!(output, "declare i64 @candle_rt_int_pow(i64, i64)").unwrap();
    writeln!(output, "declare i64 @candle_rt_int_floordiv(i64, i64)").unwrap();
    writeln!(output, "declare double @candle_rt_double_pow(double, double)").unwrap();
    writeln!(output, "declare double @candle_rt_double_floordiv(double, double)").unwrap();
    writeln!(output, "declare ptr @candle_rt_type_of(ptr)").unwrap();
    writeln!(output, "declare i64 @candle_rt_object_hash(ptr)").unwrap();
    writeln!(output, "declare i64 @candle_rt_type_id(ptr)").unwrap();
    writeln!(output, "declare ptr @candle_rt_type_name(ptr)").unwrap();
    writeln!(output, "declare ptr @candle_rt_type_parent_object(ptr)").unwrap();
    writeln!(output, "declare i1 @candle_rt_is_subclass(ptr, ptr)").unwrap();
    writeln!(output, "declare i1 @candle_rt_identical(ptr, ptr)").unwrap();
    writeln!(
        output,
        "declare void @candle_rt_type_register(i32, i32, ptr, i64)"
    )
    .unwrap();
    writeln!(output, "declare ptr @candle_rt_string_from_utf8(ptr, i64)").unwrap();
    writeln!(output, "declare ptr @candle_rt_string_concat(ptr, ptr)").unwrap();
    writeln!(output, "declare i1 @candle_rt_string_equal(ptr, ptr)").unwrap();
    writeln!(output, "declare i64 @candle_rt_string_length(ptr)").unwrap();
    writeln!(
        output,
        "declare i32 @candle_rt_string_code_point_at(ptr, i64)"
    )
    .unwrap();
    writeln!(
        output,
        "declare ptr @candle_rt_string_substring(ptr, i64, i64)"
    )
    .unwrap();
    writeln!(output, "declare i1 @candle_rt_string_contains(ptr, ptr)").unwrap();
    writeln!(output, "declare i1 @candle_rt_string_starts_with(ptr, ptr)").unwrap();
    writeln!(output, "declare i1 @candle_rt_string_ends_with(ptr, ptr)").unwrap();
    writeln!(
        output,
        "declare ptr @candle_rt_string_iterator_new(i32, ptr)"
    )
    .unwrap();
    writeln!(
        output,
        "declare i1 @candle_rt_string_iterator_move_next(ptr)"
    )
    .unwrap();
    writeln!(
        output,
        "declare i64 @candle_rt_string_iterator_current(ptr)"
    )
    .unwrap();
    writeln!(
        output,
        "declare ptr @candle_rt_generator_new(i32, ptr, ptr, i64, i64)"
    )
    .unwrap();
    writeln!(output, "declare i1 @candle_rt_generator_move_next(ptr)").unwrap();
    writeln!(output, "declare i1 @candle_rt_generator_close(ptr)").unwrap();
    writeln!(output, "declare i64 @candle_rt_generator_state(ptr)").unwrap();
    writeln!(
        output,
        "declare i64 @candle_rt_generator_get_slot(ptr, i64)"
    )
    .unwrap();
    writeln!(
        output,
        "declare void @candle_rt_generator_set_slot(ptr, i64, i64)"
    )
    .unwrap();
    writeln!(output, "declare i64 @candle_rt_generator_current(ptr)").unwrap();
    writeln!(
        output,
        "declare i1 @candle_rt_generator_yield(ptr, i64, i1, i64)"
    )
    .unwrap();
    writeln!(output, "declare i1 @candle_rt_generator_complete(ptr)").unwrap();
    writeln!(
        output,
        "declare ptr @candle_rt_async_future_new(i32, ptr, i64, i64)"
    )
    .unwrap();
    writeln!(output, "declare i1 @candle_rt_async_schedule(ptr)").unwrap();
    writeln!(output, "declare i1 @candle_rt_async_suspend(ptr, ptr, i64)").unwrap();
    writeln!(output, "declare i64 @candle_rt_async_state(ptr)").unwrap();
    writeln!(
        output,
        "declare ptr @candle_rt_stream_new(i32, ptr, ptr, i64, i64)"
    )
    .unwrap();
    writeln!(output, "declare i64 @candle_rt_stream_resume_state(ptr)").unwrap();
    writeln!(
        output,
        "declare i1 @candle_rt_stream_suspend(ptr, ptr, i64)"
    )
    .unwrap();
    writeln!(output, "declare ptr @candle_rt_stream_awaited(ptr)").unwrap();
    writeln!(output, "declare i64 @candle_rt_stream_get_slot(ptr, i64)").unwrap();
    writeln!(
        output,
        "declare void @candle_rt_stream_set_slot(ptr, i64, i64)"
    )
    .unwrap();
    writeln!(
        output,
        "declare ptr @candle_rt_stream_request_next(ptr, i32)"
    )
    .unwrap();
    writeln!(output, "declare i64 @candle_rt_stream_current(ptr)").unwrap();
    writeln!(
        output,
        "declare i1 @candle_rt_stream_yield(ptr, i64, i1, i64)"
    )
    .unwrap();
    writeln!(output, "declare i1 @candle_rt_stream_complete(ptr)").unwrap();
    writeln!(output, "declare i1 @candle_rt_stream_fail(ptr, ptr)").unwrap();
    writeln!(output, "declare i1 @candle_rt_stream_cancel(ptr)").unwrap();
    writeln!(output, "declare ptr @candle_rt_async_awaited(ptr)").unwrap();
    writeln!(output, "declare i64 @candle_rt_async_get_slot(ptr, i64)").unwrap();
    writeln!(
        output,
        "declare void @candle_rt_async_set_slot(ptr, i64, i64)"
    )
    .unwrap();
    writeln!(output, "declare i64 @candle_rt_future_state(ptr)").unwrap();
    writeln!(
        output,
        "declare i1 @candle_rt_future_complete(ptr, i64, i1)"
    )
    .unwrap();
    writeln!(output, "declare i64 @candle_rt_future_value(ptr)").unwrap();
    writeln!(output, "declare ptr @candle_rt_future_error(ptr)").unwrap();
    writeln!(output, "declare i1 @candle_rt_future_fail(ptr, ptr)").unwrap();
    writeln!(output, "declare i64 @candle_rt_scheduler_run()").unwrap();
    writeln!(output, "declare i1 @candle_rt_parallel_run(ptr, ptr, i64)").unwrap();
    writeln!(output, "declare i1 @candle_rt_parallel_run_deps(ptr, ptr, i64, ptr, i64)").unwrap();
    writeln!(output, "declare void @candle_rt_parallel_signal(i32)").unwrap();
    writeln!(output, "declare i1 @candle_rt_parallel_for(ptr, i64, i64)").unwrap();
    for ty in ["double", "int"] {
        writeln!(output, "declare i1 @candle_rt_parallel_fold_{ty}(ptr, ptr, i64, i64, ptr, i64)").unwrap();
    }
    writeln!(
        output,
        "declare i1 @candle_rt_parallel_for_reduce_add(ptr, i64, i64, ptr)"
    )
    .unwrap();
    writeln!(
        output,
        "declare i1 @candle_rt_parallel_for_reduce(ptr, i64, i64, ptr, i64)"
    )
    .unwrap();
    writeln!(output, "declare void @candle_rt_parallel_abort() noreturn").unwrap();
    writeln!(output, "declare ptr @candle_rt_box_int(i64)").unwrap();
    writeln!(output, "declare ptr @candle_rt_box_double(double)").unwrap();
    writeln!(output, "declare ptr @candle_rt_box_bool(i1)").unwrap();
    writeln!(output, "declare ptr @candle_rt_box_char(i32)").unwrap();
    writeln!(output, "declare i64 @candle_rt_unbox_int(ptr)").unwrap();
    writeln!(output, "declare double @candle_rt_unbox_double(ptr)").unwrap();
    writeln!(output, "declare i1 @candle_rt_unbox_bool(ptr)").unwrap();
    writeln!(output, "declare i32 @candle_rt_unbox_char(ptr)").unwrap();
    writeln!(output, "declare ptr @candle_rt_assert_ref(ptr, i32)").unwrap();
    writeln!(output, "declare ptr @candle_rt_null_assert(ptr)").unwrap();
    writeln!(output, "declare ptr @candle_rt_list_new(i32, i1)").unwrap();
    let inline_lists = wasm_exports.is_none() && !linkage.is_empty() && cfg!(target_pointer_width = "64");
    if inline_lists {
        if matching_runtime {
            output.push_str(include_str!("../native_list_header.ll.in"));
            output.push('\n');
        } else {
            writeln!(output, "declare i64 @candle_rt_list_length(ptr) nounwind willreturn readonly argmemonly").unwrap();
            writeln!(output, "declare ptr @candle_rt_list_data(ptr) nounwind willreturn readonly argmemonly").unwrap();
            writeln!(output, "declare ptr @candle_rt_list_data_mut(ptr) nounwind willreturn readonly argmemonly").unwrap();
        }
        output.push_str(include_str!("../native_lists.ll.in"));
        output.push('\n');
    } else {
        writeln!(output, "declare i64 @candle_rt_list_length(ptr)").unwrap();
        writeln!(output, "declare i1 @candle_rt_exception_has()").unwrap();
    }
    writeln!(output, "declare void @candle_rt_list_add(ptr, i64)").unwrap();
    writeln!(output, "declare i1 @candle_rt_list_contains(ptr, i64)").unwrap();
    writeln!(output, "declare i64 @candle_rt_list_get(ptr, i64)").unwrap();
    writeln!(output, "declare i1 @candle_rt_list_set(ptr, i64, i64)").unwrap();
    writeln!(output, "declare i1 @candle_rt_list_remove(ptr, i64)").unwrap();
    writeln!(output, "declare ptr @candle_rt_map_new(i32, i1, i1)").unwrap();
    writeln!(output, "declare i64 @candle_rt_map_length(ptr)").unwrap();
    writeln!(output, "declare i64 @candle_rt_map_get(ptr, i64)").unwrap();
    writeln!(output, "declare void @candle_rt_map_set(ptr, i64, i64)").unwrap();
    writeln!(output, "declare i1 @candle_rt_map_contains_key(ptr, i64)").unwrap();
    writeln!(output, "declare i1 @candle_rt_map_remove(ptr, i64)").unwrap();
    writeln!(output, "declare ptr @candle_rt_map_keys(i32, ptr)").unwrap();
    writeln!(output, "declare ptr @candle_rt_map_values(i32, ptr)").unwrap();
    writeln!(output, "declare ptr @candle_rt_set_to_list(i32, ptr)").unwrap();
    writeln!(output, "declare ptr @candle_rt_set_new(i32, i1)").unwrap();
    writeln!(output, "declare i64 @candle_rt_set_length(ptr)").unwrap();
    writeln!(output, "declare i1 @candle_rt_set_add(ptr, i64)").unwrap();
    writeln!(output, "declare i1 @candle_rt_set_contains(ptr, i64)").unwrap();
    writeln!(output, "declare i1 @candle_rt_set_remove(ptr, i64)").unwrap();
    writeln!(output, "declare ptr @candle_rt_list_iterator_new(i32, ptr)").unwrap();
    writeln!(output, "declare i1 @candle_rt_list_iterator_move_next(ptr)").unwrap();
    writeln!(output, "declare i64 @candle_rt_list_iterator_current(ptr)").unwrap();
    writeln!(output, "declare ptr @candle_rt_object_new(i32, i64, i64)").unwrap();
    writeln!(output, "declare i64 @candle_rt_object_get_i64(ptr, i64)").unwrap();
    writeln!(
        output,
        "declare void @candle_rt_object_set_i64(ptr, i64, i64)"
    )
    .unwrap();
    writeln!(output, "declare double @candle_rt_object_get_f64(ptr, i64)").unwrap();
    writeln!(
        output,
        "declare void @candle_rt_object_set_f64(ptr, i64, double)"
    )
    .unwrap();
    writeln!(output, "declare ptr @candle_rt_object_get_ref(ptr, i64)").unwrap();
    writeln!(
        output,
        "declare void @candle_rt_object_set_ref(ptr, i64, ptr)"
    )
    .unwrap();
    writeln!(output, "declare void @candle_rt_gc_add_root(ptr)").unwrap();
    writeln!(output, "declare void @candle_rt_gc_remove_root(ptr)").unwrap();
    if matching_runtime && inline_lists {
        writeln!(output, "declare void @candle_rt_gc_add_frame(ptr, i64)").unwrap();
        writeln!(output, "declare void @candle_rt_gc_remove_frame(ptr, i64)").unwrap();
        writeln!(output, "declare void @llvm.memset.p0.i64(ptr, i8, i64, i1 immarg)").unwrap();
    }
    writeln!(output, "declare void @candle_rt_gc_shutdown()").unwrap();
    writeln!(output, "declare void @candle_rt_exception_set(ptr)").unwrap();
    writeln!(output, "declare ptr @candle_rt_exception_take()").unwrap();
    writeln!(output, "declare i1 @candle_rt_exception_matches(ptr, i32)").unwrap();
    writeln!(
        output,
        "declare void @candle_rt_exception_report_unhandled()"
    )
    .unwrap();
    writeln!(output, "declare ptr @candle_rt_cell_new(i64, i1)").unwrap();
    writeln!(output, "declare i64 @candle_rt_cell_get(ptr)").unwrap();
    writeln!(output, "declare void @candle_rt_cell_set(ptr, i64)").unwrap();
    writeln!(output, "declare ptr @candle_rt_atomic_int_new(i64)").unwrap();
    writeln!(output, "declare i64 @candle_rt_atomic_int_load(ptr)").unwrap();
    writeln!(output, "declare void @candle_rt_atomic_int_store(ptr, i64)").unwrap();
    writeln!(output, "declare i64 @candle_rt_atomic_int_add(ptr, i64)").unwrap();
    writeln!(output, "declare i1 @candle_rt_atomic_int_compare_and_swap(ptr, i64, i64)").unwrap();
    writeln!(output, "declare ptr @candle_rt_closure_new(ptr, i64, i64)").unwrap();
    writeln!(output, "declare ptr @candle_rt_closure_function(ptr)").unwrap();
    writeln!(output, "declare void @candle_rt_null_function_call() noreturn").unwrap();
    writeln!(output, "declare i64 @candle_rt_closure_get(ptr, i64)").unwrap();
    writeln!(output, "declare void @candle_rt_closure_set(ptr, i64, i64)").unwrap();
    writeln!(output, "declare void @candle_rt_print_string(ptr)").unwrap();
    writeln!(output, "declare void @candle_rt_print_exception(ptr)").unwrap();
    writeln!(output, "declare ptr @candle_rt_exception_to_string(ptr)").unwrap();
    // The built-in exception classes have a virtual `toString`; the vtable
    // refers to this symbol, so it must exist. It simply forwards to the
    // runtime (messages live in field 0 of an exception instance).
    output.push_str(
        "define ptr @Exception__toString(ptr %self) {\n  %result = call ptr @candle_rt_exception_to_string(ptr %self)\n  ret ptr %result\n}\n",
    );

    // Panum Array functions
    writeln!(output, "declare ptr @candle_array_allocate(ptr, i8)").unwrap();
    writeln!(output, "declare ptr @candle_array_from_buffer(ptr, ptr)").unwrap();
    writeln!(output, "declare double @candle_array_get_flat(ptr, i64)").unwrap();
    writeln!(output, "declare void @candle_array_set_flat(ptr, i64, double)").unwrap();
    writeln!(output, "declare ptr @candle_array_add(ptr, ptr)").unwrap();
    writeln!(output, "declare ptr @candle_array_sub(ptr, ptr)").unwrap();
    writeln!(output, "declare ptr @candle_array_mul(ptr, ptr)").unwrap();
    writeln!(output, "declare ptr @candle_array_div(ptr, ptr)").unwrap();
    writeln!(output, "declare double @candle_array_sum(ptr)").unwrap();
    writeln!(output, "declare double @candle_array_max(ptr)").unwrap();
    writeln!(output, "declare double @candle_array_min(ptr)").unwrap();
    writeln!(output, "declare ptr @candle_array_convolve(ptr, ptr, i64)").unwrap();
    writeln!(output, "declare ptr @candle_array_matmul(ptr, ptr)").unwrap();
    writeln!(output, "declare ptr @candle_array_solve(ptr, ptr)").unwrap();
    writeln!(output, "declare ptr @candle_array_fast_matmul(ptr, ptr)").unwrap();
    writeln!(output, "declare double @candle_array_dot(ptr, ptr)").unwrap();
    writeln!(output, "declare double @candle_array_squared_deviations(ptr, double)").unwrap();
    writeln!(output, "declare ptr @candle_array_transpose(ptr)").unwrap();
    writeln!(output, "declare ptr @candle_array_fill(ptr, double)").unwrap();
    writeln!(output, "declare ptr @candle_array_iota(ptr, double, double)").unwrap();
    writeln!(output, "declare ptr @candle_array_copy(ptr)").unwrap();
    writeln!(output, "declare double @candle_array_parallel_reduce_closure(ptr, ptr, double)").unwrap();
    writeln!(output, "declare ptr @candle_array_parallel_map(ptr, ptr)").unwrap();
    writeln!(output, "declare ptr @candle_array_parallel_map_closure(ptr, ptr)").unwrap();
    writeln!(output, "declare ptr @candle_array_view(ptr, ptr, ptr, i64)").unwrap();
    writeln!(output, "declare i64 @candle_array_size(ptr)").unwrap();
    writeln!(output, "declare i64 @candle_array_ndim(ptr)").unwrap();
    writeln!(output, "declare i64 @candle_array_dtype(ptr)").unwrap();
    writeln!(output, "declare ptr @candle_array_shape(ptr, i32)").unwrap();

    writeln!(output).unwrap();
    emit_checked_integer_helpers(&mut output);

    // Index the fixed preamble once, before emitting any user functions. Looking
    // for a substring in the growing IR was quadratic and mistook an earlier
    // call for a declaration (leaving forward-referenced externals undeclared).
    let mut declared: HashSet<String> = output
        .lines()
        .filter(|line| line.starts_with("declare ") || line.starts_with("define "))
        .filter_map(|line| line.split_once('@')?.1.split_once('('))
        .map(|(name, _)| name.to_owned())
        .collect();
    let mut function_values = HashSet::new();

    for (value, index) in &strings {
        let bytes = value.as_bytes();
        writeln!(
            output,
            "@.candle.str.{index} = private unnamed_addr constant [{} x i8] c\"{}\\00\", align 1",
            bytes.len() + 1,
            escape_llvm_bytes(bytes)
        )
        .unwrap();
    }
    if !strings.is_empty() {
        writeln!(output).unwrap();
    }
    for ty in &module.types {
        writeln!(
            output,
            "@.candle.type.{} = private unnamed_addr constant [{} x i8] c\"{}\\00\", align 1",
            ty.id,
            ty.name.len() + 1,
            escape_llvm_bytes(ty.name.as_bytes())
        )
        .unwrap();
    }
    if !module.types.is_empty() {
        writeln!(output).unwrap();
    }
    for field in &module.statics {
        writeln!(
            output,
            "@{} = internal global {} {}, align {}",
            llvm_symbol(&field.name),
            llvm_type(field.ty),
            llvm_zero(field.ty),
            llvm_align(field.ty)
        )
        .unwrap();
    }
    if !module.statics.is_empty() {
        writeln!(output).unwrap();
    }

    let mut probes = HashMap::new();
    let mut labels = HashMap::new();
    let mut init = String::new();
    if inline_lists && matching_runtime {
        init.push_str("  call void @candle_rt_list_header_v1()\n");
    }
    if let Some(mode) = profile {
        let mut names = String::new();
        for instruction in module.functions.iter().flat_map(|f| &f.blocks).flat_map(|b| &b.instructions) {
            if let Instruction::ParallelSignal { label, .. } = instruction {
                let n = labels.len();
                if let std::collections::hash_map::Entry::Vacant(slot) = labels.entry(label.as_str()) {
                    slot.insert(n);
                    writeln!(output, "@.candle.signal.{n} = private constant [{} x i8] c\"{}\\00\"",
                        label.len()+1, escape_llvm_bytes(label.as_bytes())).unwrap();
                }
            }
        }
        if !labels.is_empty() {
            output.push_str("declare void @candle_dev_label(i32, ptr, i64)\n");
        }
        if !matches!(mode, ProbeMode::Timeline) {
            for function in &module.functions {
                if let ProbeMode::Focus(pattern) = mode {
                    // Filter at compile time. Unmatched functions have no hooks and
                    // remain eligible for the same inlining as a normal Release build.
                    if function.is_external || !pattern.split(',').any(|p| function.name.contains(p)) {
                        continue;
                    }
                }
                probes.insert(function.name.as_str(), probes.len());
                names.push_str(&function.name);
                names.push('\n');
            }
            if probes.is_empty() && matches!(mode, ProbeMode::Focus(_)) {
                return Err(CodegenError { message: "no reachable Candle function matched --focus".into() });
            }
            output.push_str("declare void @candle_dev_enter(i32)\ndeclare void @candle_dev_leave()\n");
        }
        output.push_str("declare void @candle_dev_init(ptr, i64)\n");
        writeln!(output, "@.candle.probes = private constant [{} x i8] c\"{}\\00\"",
            names.len() + 1, escape_llvm_bytes(names.as_bytes())).unwrap();
        writeln!(init, "  call void @candle_dev_init(ptr @.candle.probes, i64 {})", names.len()).unwrap();
    }
    let math_wrappers = roots::verified_wrappers(&module.functions);
    let guarded_leaves = if inline_lists && profile.is_none() {
        roots::verified_guarded_leaves(&module.functions, &math_wrappers)
    } else {
        HashSet::new()
    };
    let mut fixed = if profile.is_none() && wasm_exports.is_none() {
        fixed::Plan::new(&signatures)
    } else {
        fixed::Plan::default()
    };
    for function in &module.functions {
        if function.is_external {
            // The runtime's own `declare` list is emitted unconditionally at
            // the top of the module, so an `ellipsis` declaration that points
            // at one of those symbols must not declare it twice (clang rejects
            // the module with "invalid redefinition of function").
            if declared.insert(llvm_symbol(native_function_name(&function.name))) {
                emit_declare(&mut output, function);
            }
            continue;
        }
        for instruction in function.blocks.iter().flat_map(|block| &block.instructions) {
            if let Instruction::ConstFunction { function: target, .. } = instruction {
                function_values.insert(target.as_str());
            }
        }
        emit_function(&mut output, function, &signatures, &strings, &math_wrappers, &guarded_leaves, linkage, if wasm_exports.is_some() { 4 } else { 8 }, &probes, &labels, &mut fixed, inline_lists, matching_runtime && inline_lists)?;
    }
    fixed.finish(&mut output);

    // 函数值（ConstFunction）要求被调用者走 closure ABI：(ptr %env, args...)。
    // 顶层普通函数（如 `int bump(int a)`）没有 env 参数，`candle_rt_closure_new(ptr @bump, ...)`
    // 之后间接调用会把第一个实参当 env 传进去，结果全错（实测返回垃圾）。
    // 为这类函数生成一个适配 thunk：`__candle_fnval_<name>(ptr env, args...)`，
    // 把 args 原样转给真正的函数。lambda 本身已是 closure ABI，不需要 thunk。
    for function in &module.functions {
        if !function_values.contains(function.name.as_str()) {
            continue;
        }
        let has_env_parameter = function
            .parameters
            .first()
            .is_some_and(|p| p.ty == CirType::Ptr);
        if has_env_parameter {
            continue;
        }
        emit_function_value_thunk(&mut output, function, linkage);
    }

    if let Some(exports) = wasm_exports {
        wasm::entry_points(&mut output, module, exports)?;
        return Ok(output);
    }
    if let Some(main) = module
        .functions
        .iter()
        .find(|function| function.name == "main")
    {
        let async_main = main.parameters.is_empty()
            && matches!(main.return_type, CirType::Object(_))
            && module
                .functions
                .iter()
                .any(|function| function.name == "main__resume" && function.async_resume);
        if main.return_type == CirType::Int && main.parameters.is_empty() {
            writeln!(output, "define i32 @main() {{").unwrap();
            writeln!(output, "entry:").unwrap();
            output.push_str(&init);
            for ty in &module.types {
                writeln!(output, "  %type_name_{} = getelementptr inbounds [{} x i8], ptr @.candle.type.{}, i64 0, i64 0", ty.id, ty.name.len() + 1, ty.id).unwrap();
                writeln!(output, "  call void @candle_rt_type_register(i32 {}, i32 {}, ptr %type_name_{}, i64 {})", ty.id, ty.parent_id, ty.id, ty.name.len()).unwrap();
            }
            for field in &module.statics {
                if is_gc_reference(field.ty) {
                    writeln!(
                        output,
                        "  call void @candle_rt_gc_add_root(ptr @{})",
                        llvm_symbol(&field.name)
                    )
                    .unwrap();
                }
            }
            for initializer in &module.static_initializers {
                writeln!(
                    output,
                    "  call void @{}()",
                    llvm_symbol(&initializer.function)
                )
                .unwrap();
            }
            writeln!(output, "  %candle_exit = call i64 @candle_main()").unwrap();
            writeln!(output, "  %unhandled = call i1 @candle_rt_exception_has()").unwrap();
            writeln!(
                output,
                "  br i1 %unhandled, label %exception_exit, label %normal_exit"
            )
            .unwrap();
            writeln!(output, "exception_exit:").unwrap();
            writeln!(
                output,
                "  call void @candle_rt_exception_report_unhandled()"
            )
            .unwrap();
            writeln!(output, "  call void @candle_rt_gc_shutdown()").unwrap();
            writeln!(output, "  ret i32 1").unwrap();
            writeln!(output, "normal_exit:").unwrap();
            writeln!(output, "  call void @candle_rt_gc_shutdown()").unwrap();
            writeln!(output, "  %native_exit = trunc i64 %candle_exit to i32").unwrap();
            writeln!(output, "  ret i32 %native_exit").unwrap();
            writeln!(output, "}}").unwrap();
        } else if async_main {
            writeln!(output, "define i32 @main() {{").unwrap();
            writeln!(output, "entry:").unwrap();
            output.push_str(&init);
            for ty in &module.types {
                writeln!(output, "  %type_name_{} = getelementptr inbounds [{} x i8], ptr @.candle.type.{}, i64 0, i64 0", ty.id, ty.name.len() + 1, ty.id).unwrap();
                writeln!(output, "  call void @candle_rt_type_register(i32 {}, i32 {}, ptr %type_name_{}, i64 {})", ty.id, ty.parent_id, ty.id, ty.name.len()).unwrap();
            }
            for field in &module.statics {
                if is_gc_reference(field.ty) {
                    writeln!(
                        output,
                        "  call void @candle_rt_gc_add_root(ptr @{})",
                        llvm_symbol(&field.name)
                    )
                    .unwrap();
                }
            }
            for initializer in &module.static_initializers {
                writeln!(
                    output,
                    "  call void @{}()",
                    llvm_symbol(&initializer.function)
                )
                .unwrap();
            }
            writeln!(output, "  %main_future_root = alloca ptr, align 8").unwrap();
            writeln!(output, "  store ptr null, ptr %main_future_root, align 8").unwrap();
            writeln!(
                output,
                "  call void @candle_rt_gc_add_root(ptr %main_future_root)"
            )
            .unwrap();
            writeln!(output, "  %main_future = call ptr @candle_main()").unwrap();
            writeln!(
                output,
                "  store ptr %main_future, ptr %main_future_root, align 8"
            )
            .unwrap();
            writeln!(
                output,
                "  %scheduled_tasks = call i64 @candle_rt_scheduler_run()"
            )
            .unwrap();
            writeln!(
                output,
                "  %main_state = call i64 @candle_rt_future_state(ptr %main_future)"
            )
            .unwrap();
            writeln!(output, "  switch i64 %main_state, label %async_pending [ i64 1, label %async_complete i64 2, label %async_failed ]").unwrap();
            writeln!(output, "async_complete:").unwrap();
            writeln!(
                output,
                "  %async_exit_raw = call i64 @candle_rt_future_value(ptr %main_future)"
            )
            .unwrap();
            writeln!(output, "  %async_exit = trunc i64 %async_exit_raw to i32").unwrap();
            writeln!(
                output,
                "  call void @candle_rt_gc_remove_root(ptr %main_future_root)"
            )
            .unwrap();
            writeln!(output, "  call void @candle_rt_gc_shutdown()").unwrap();
            writeln!(output, "  ret i32 %async_exit").unwrap();
            writeln!(output, "async_failed:").unwrap();
            writeln!(
                output,
                "  %async_error = call ptr @candle_rt_future_error(ptr %main_future)"
            )
            .unwrap();
            writeln!(
                output,
                "  call void @candle_rt_exception_set(ptr %async_error)"
            )
            .unwrap();
            writeln!(
                output,
                "  call void @candle_rt_exception_report_unhandled()"
            )
            .unwrap();
            writeln!(
                output,
                "  call void @candle_rt_gc_remove_root(ptr %main_future_root)"
            )
            .unwrap();
            writeln!(output, "  call void @candle_rt_gc_shutdown()").unwrap();
            writeln!(output, "  ret i32 1").unwrap();
            writeln!(output, "async_pending:").unwrap();
            writeln!(
                output,
                "  call void @candle_rt_gc_remove_root(ptr %main_future_root)"
            )
            .unwrap();
            writeln!(output, "  call void @candle_rt_gc_shutdown()").unwrap();
            writeln!(output, "  ret i32 1").unwrap();
            writeln!(output, "}}").unwrap();
        }
    }
    Ok(output)
}

/// Keep the fast path in LLVM, where constant divisors can be folded or
/// strength-reduced. Neither sdiv nor srem is valid for MIN / -1 or x / 0.
/// Delegate those pairs to the runtime to preserve the exact Candle error.
/// Separate helpers keep the caller's basic blocks and phi edges intact.
fn emit_checked_integer_helpers(output: &mut String) {
    for operation in ["divide", "remainder", "floordiv"] {
        writeln!(output, "define private i64 @.candle.int.{operation}(i64 %x, i64 %y) alwaysinline {{").unwrap();
        output.push_str(
            "entry:
  %zero = icmp eq i64 %y, 0
  %min = icmp eq i64 %x, -9223372036854775808
  %minus_one = icmp eq i64 %y, -1
  %overflow = and i1 %min, %minus_one
  %bad = or i1 %zero, %overflow
  br i1 %bad, label %fail, label %ok
fail:
",
        );
        writeln!(output, "  %fallback = call i64 @candle_rt_int_{operation}(i64 %x, i64 %y)").unwrap();
        output.push_str("  ret i64 %fallback\nok:\n");
        match operation {
            "divide" => output.push_str("  %value = sdiv i64 %x, %y\n"),
            "remainder" => output.push_str("  %value = srem i64 %x, %y\n"),
            // Truncation differs from floor only for negative non-integral
            // quotients. A quotient of MIN always has a zero remainder.
            "floordiv" => output.push_str(
                "  %quotient = sdiv i64 %x, %y
  %remainder = srem i64 %x, %y
  %fraction = icmp ne i64 %remainder, 0
  %sign = xor i64 %x, %y
  %negative = icmp slt i64 %sign, 0
  %adjust = and i1 %fraction, %negative
  %delta = zext i1 %adjust to i64
  %value = sub i64 %quotient, %delta
",
            ),
            _ => unreachable!(),
        }
        output.push_str("  ret i64 %value\n}\n\n");
    }
}

/// Emits `declare T @name(args)` for an `ellipsis T name(...);` declaration.
///
/// Such a function has no body in this module: the symbol is provided by the
/// Candle runtime or another linked library, so it must be declared, not
/// defined (a bodyless `define` with `unreachable` would shadow the real
/// implementation and crash at the call site).
fn emit_declare(output: &mut String, function: &Function) {
    if !function.native_abi.is_empty() {
        return native_abi::emit(output, function);
    }
    write!(
        output,
        "declare {} @{}(",
        llvm_type(function.return_type),
        llvm_symbol(native_function_name(&function.name))
    )
    .unwrap();
    for (index, parameter) in function.parameters.iter().enumerate() {
        if index > 0 {
            output.push_str(", ");
        }
        write!(output, "{}", llvm_type(parameter.ty)).unwrap();
    }
    writeln!(output, ")").unwrap();
}

fn dependency_symbol(function: &Function, id: u32) -> String {
    llvm_symbol(&format!(".parallel.deps.{}.{id}", function.name))
}

fn emit_function(
    output: &mut String,
    function: &Function,
    signatures: &HashMap<&str, &Function>,
    strings: &HashMap<String, usize>,
    math_wrappers: &HashSet<&str>,
    guarded_leaves: &HashSet<&str>,
    linkage: &str,
    pointer_align: u8,
    probes: &HashMap<&str, usize>,
    labels: &HashMap<&str, usize>,
    fixed: &mut fixed::Plan,
    inline_lists: bool,
    group_roots: bool,
) -> Result<(), CodegenError> {
    for instruction in function.blocks.iter().flat_map(|block| &block.instructions) {
        if let Instruction::ParallelRun { id, dependencies, .. } = instruction {
            if dependencies.is_empty() {
                continue;
            }
            let symbol = dependency_symbol(function, *id);
            write!(output, "@{symbol} = private unnamed_addr constant [{} x i64] [", dependencies.len()).unwrap();
            for (i, &(signal, task)) in dependencies.iter().enumerate() {
                if i != 0 { output.push_str(", "); }
                let edge = (u64::from(signal) << 32) | u64::from(task);
                write!(output, "i64 {edge}").unwrap();
            }
            writeln!(output, "], align 8").unwrap();
        }
    }
    write!(
        output,
        "define {linkage}{} @{}(",
        llvm_type(function.return_type),
        llvm_symbol(native_function_name(&function.name))
    )
    .unwrap();
    for (index, parameter) in function.parameters.iter().enumerate() {
        if index > 0 {
            output.push_str(", ");
        }
        write!(output, "{} %arg{index}", llvm_type(parameter.ty)).unwrap();
    }
    writeln!(output, ") {{").unwrap();
    writeln!(output, "entry:").unwrap();
    let list_checks = inline_lists && function.blocks.iter()
        .flat_map(|b| &b.instructions)
        .any(|i| matches!(i, Instruction::ListGet { .. } | Instruction::ListSet { .. }));
    if list_checks {
        writeln!(output, "  %pending_slot = call ptr @candle_rt_exception_slot()").unwrap();
    }
    let probe = probes.get(function.name.as_str());
    if let Some(id) = probe {
        writeln!(output, "  call void @candle_dev_enter(i32 {id})").unwrap();
    }
    // Each parallel call joins its workers before returning. Its temporary
    // arrays / reduction slot can be reused on the next loop iteration.
    // An alloca in the loop body instead grows the stack until function exit.
    for instruction in function.blocks.iter().flat_map(|block| &block.instructions) {
        match instruction {
            Instruction::ParallelRun { id, tasks, .. } => {
                let count = tasks.len();
                writeln!(output, "  %parallel_tasks_{id} = alloca [{count} x ptr], align 8").unwrap();
                writeln!(output, "  %parallel_envs_{id} = alloca [{count} x ptr], align 8").unwrap();
            }
            Instruction::ParallelForRun { id, closure: None, reduction_local: Some(local), .. }
                if local_type(function, *local)? == CirType::Int => {
                writeln!(output, "  %parallel_reduce_slot_{id} = alloca i64, align 8").unwrap();
            }
            _ => {}
        }
    }
    let mut roots = RootPlan::with_guarded_calls(function, math_wrappers, guarded_leaves);
    roots.profiled = probe.is_some();
    // Ordinary calls own disjoint stack frames, even under recursion. Keep
    // every existing root, but publish the whole frame under one lock.
    let mut slot = 0;
    if group_roots && roots.locals && !function.generator_resume && !function.generator_close && !function.async_resume {
        let count = roots.values.iter().filter(|&&r| r).count()
            + function.locals.iter().filter(|l| is_gc_reference(l.ty)).count();
        if count >= 2 {
            roots.frame_size = count;
            writeln!(output, "  %root_frame = alloca [{count} x ptr], align 8").unwrap();
            writeln!(output, "  call void @llvm.memset.p0.i64(ptr align 8 %root_frame, i8 0, i64 {}, i1 false)", count * 8).unwrap();
            writeln!(output, "  call void @candle_rt_gc_add_frame(ptr %root_frame, i64 {count})").unwrap();
        }
    }
    for (value, &rooted) in roots.values.iter().enumerate() {
        if rooted {
            if roots.frame_size != 0 {
                writeln!(output, "  %rootv{value} = getelementptr ptr, ptr %root_frame, i64 {slot}").unwrap();
                slot += 1;
                continue;
            }
            writeln!(output, "  %rootv{value} = alloca ptr, align 8").unwrap();
            writeln!(output, "  store ptr null, ptr %rootv{value}, align 8").unwrap();
            writeln!(
                output,
                "  call void @candle_rt_gc_add_root(ptr %rootv{value})"
            )
            .unwrap();
        }
    }
    for local in &function.locals {
        if roots.frame_size != 0 && is_gc_reference(local.ty) {
            writeln!(output, "  %local{} = getelementptr ptr, ptr %root_frame, i64 {slot}", local.id).unwrap();
            slot += 1;
            continue;
        }
        writeln!(
            output,
            "  %local{} = alloca {}, align {}",
            local.id,
            llvm_type(local.ty),
            llvm_align(local.ty)
        )
        .unwrap();
        if is_gc_reference(local.ty) {
            writeln!(output, "  store ptr null, ptr %local{}, align 8", local.id).unwrap();
            if roots.locals {
                writeln!(output, "  call void @candle_rt_gc_add_root(ptr %local{})", local.id).unwrap();
            }
        }
    }
    debug_assert_eq!(slot, roots.frame_size);
    if function.generator_resume || function.generator_close || function.async_resume {
        for local in &function.locals {
            let is_async_owner = function.async_resume
                && function.parameters.first().is_some_and(|parameter| {
                    matches!(parameter.name.as_str(), "__future" | "__stream")
                        && parameter.local == local.id
                });
            if is_async_owner {
                writeln!(output, "  store ptr %arg0, ptr %local{}, align 8", local.id).unwrap();
                continue;
            }
            let frame_get = if function.async_resume && function.generator_resume {
                "candle_rt_stream_get_slot"
            } else if function.async_resume {
                "candle_rt_async_get_slot"
            } else {
                "candle_rt_generator_get_slot"
            };
            writeln!(
                output,
                "  %generator_slot_raw_{} = call i64 @{}(ptr %arg0, i64 {})",
                local.id, frame_get, local.id
            )
            .unwrap();
            match local.ty {
                ty if is_gc_reference(ty) || ty == CirType::Function => writeln!(
                    output,
                    "  %generator_slot_{} = inttoptr i64 %generator_slot_raw_{} to ptr",
                    local.id, local.id
                )
                .unwrap(),
                CirType::Double => writeln!(
                    output,
                    "  %generator_slot_{} = bitcast i64 %generator_slot_raw_{} to double",
                    local.id, local.id
                )
                .unwrap(),
                CirType::Bool => writeln!(
                    output,
                    "  %generator_slot_{} = trunc i64 %generator_slot_raw_{} to i1",
                    local.id, local.id
                )
                .unwrap(),
                CirType::Char => writeln!(
                    output,
                    "  %generator_slot_{} = trunc i64 %generator_slot_raw_{} to i32",
                    local.id, local.id
                )
                .unwrap(),
                _ => writeln!(
                    output,
                    "  %generator_slot_{} = add i64 0, %generator_slot_raw_{}",
                    local.id, local.id
                )
                .unwrap(),
            }
            writeln!(
                output,
                "  store {} %generator_slot_{}, ptr %local{}, align {}",
                llvm_type(local.ty),
                local.id,
                local.id,
                llvm_align(local.ty)
            )
            .unwrap();
        }
        writeln!(
            output,
            "  %generator_state = call i64 @{}(ptr %arg0)",
            if function.async_resume && function.generator_resume {
                "candle_rt_stream_resume_state"
            } else if function.async_resume {
                "candle_rt_async_state"
            } else {
                "candle_rt_generator_state"
            }
        )
        .unwrap();
        writeln!(
            output,
            "  switch i64 %generator_state, label %generator_invalid ["
        )
        .unwrap();
        if function.generator_close {
            for (state, block) in &function.generator_dispatch {
                writeln!(output, "    i64 {state}, label %bb{block}").unwrap();
            }
        } else {
            // The scheduler can only enter the initial state and explicit
            // suspension continuations. A switch edge to every ordinary block
            // would break SSA dominance and add bogus predecessors to phis.
            let mut states = HashSet::from([0]);
            for block in &function.blocks {
                match block.terminator {
                    Terminator::GeneratorYield { resume_block, .. }
                    | Terminator::AsyncSuspend { resume_block, .. }
                    | Terminator::StreamSuspend { resume_block, .. }
                    | Terminator::StreamYield { resume_block, .. } => {
                        states.insert(resume_block);
                    }
                    _ => {}
                }
            }
            for block in &function.blocks {
                if states.contains(&block.id) {
                    writeln!(output, "    i64 {}, label %bb{}", block.id, block.id).unwrap();
                }
            }
        }
        writeln!(output, "  ]").unwrap();
        writeln!(output, "generator_invalid:").unwrap();
        emit_root_cleanup(output, function, &roots);
        if function.async_resume || function.return_type == CirType::Void {
            writeln!(output, "  ret void").unwrap();
        } else {
            writeln!(output, "  ret i1 false").unwrap();
        }
    } else {
        for (index, parameter) in function.parameters.iter().enumerate() {
            writeln!(
                output,
                "  store {} %arg{index}, ptr %local{}, align {}",
                llvm_type(parameter.ty),
                parameter.local,
                llvm_align(parameter.ty)
            )
            .unwrap();
        }
        writeln!(output, "  br label %bb{}", function.blocks[0].id).unwrap();
    }

    let mut site = 0usize;
    let mut fixed = fixed.function();
    for block in &function.blocks {
        fixed.begin_block();
        let range_guard = if list_checks { list_exception_exit(function, block) } else { None };
        writeln!(output, "bb{}:", block.id).unwrap();
        for instruction in &block.instructions {
            if let Instruction::ParallelSignal { signal, label } = instruction {
                if let Some(n) = labels.get(label.as_str()) {
                    writeln!(output, "  call void @candle_dev_label(i32 {signal}, ptr @.candle.signal.{n}, i64 {})", label.len()).unwrap();
                }
            }
            let native = match instruction {
                Instruction::Call { function: callee, .. } if roots.profiled &&
                    signatures.get(callee.as_str()).is_some_and(|f| f.is_external) => probes.get(callee.as_str()),
                _ => None,
            };
            if let Some(id) = native {
                writeln!(output, "  call void @candle_dev_enter(i32 {id})").unwrap();
            }
            if !fixed.emit(output, instruction) {
                emit_instruction(output, instruction, function, signatures, strings, site, pointer_align, inline_lists, list_checks, range_guard)?;
            }
            if native.is_some() {
                output.push_str("  call void @candle_dev_leave()\n");
            }
            site += 1;
            if let Some(result) = instruction.result() {
                if is_gc_reference(value_type(function, result)?) && roots.values[result as usize] {
                    writeln!(
                        output,
                        "  store ptr %v{result}, ptr %rootv{result}, align 8"
                    )
                    .unwrap();
                }
            }
        }
        emit_terminator(output, block, function, &roots)?;
    }
    writeln!(output, "}}\n").unwrap();
    Ok(())
}


/// 生成一个 closure ABI 适配 thunk（见调用处的注释）。
fn emit_function_value_thunk(output: &mut String, function: &Function, linkage: &str) {
    write!(
        output,
        "define {linkage}{} @__candle_fnval_{}(ptr %env",
        llvm_type(function.return_type),
        llvm_symbol(&function.name)
    )
    .unwrap();
    for (index, parameter) in function.parameters.iter().enumerate() {
        write!(output, ", {} %arg{index}", llvm_type(parameter.ty)).unwrap();
    }
    writeln!(output, ") {{").unwrap();
    writeln!(output, "entry:").unwrap();
    if let Some(result) = (function.return_type != CirType::Void).then_some("%ret") {
        write!(output, "  {result} = ").unwrap();
    } else {
        output.push_str("  ");
    }
    write!(
        output,
        "call {} @{}(",
        llvm_type(function.return_type),
        native_abi::symbol(function)
    )
    .unwrap();
    for (index, parameter) in function.parameters.iter().enumerate() {
        if index > 0 {
            output.push_str(", ");
        }
        write!(output, "{} %arg{index}", llvm_type(parameter.ty)).unwrap();
    }
    writeln!(output, ")").unwrap();
    if function.return_type != CirType::Void {
        writeln!(output, "  ret {} %ret", llvm_type(function.return_type)).unwrap();
    } else {
        writeln!(output, "  ret void").unwrap();
    }
    writeln!(output, "}}").unwrap();
}
