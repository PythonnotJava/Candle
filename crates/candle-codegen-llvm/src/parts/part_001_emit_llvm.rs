use std::{collections::HashMap, fmt::Write};

use candle_ast::{BinaryOperator, UnaryOperator};
use candle_cir::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodegenError {
    pub message: String,
}

pub fn emit_llvm(module: &Module, module_name: &str) -> Result<String, CodegenError> {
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
    writeln!(output).unwrap();
    writeln!(output, "declare void @candle_rt_stdout_write(ptr, i1)").unwrap();
    writeln!(output, "declare void @candle_rt_stderr_write(ptr, i1)").unwrap();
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
    writeln!(output, "declare i1 @candle_rt_parallel_run(ptr, i64)").unwrap();
    writeln!(output, "declare i1 @candle_rt_parallel_for(ptr, i64, i64)").unwrap();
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
    writeln!(output, "declare i64 @candle_rt_list_length(ptr)").unwrap();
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
    writeln!(output, "declare void @candle_rt_gc_shutdown()").unwrap();
    writeln!(output, "declare void @candle_rt_exception_set(ptr)").unwrap();
    writeln!(output, "declare i1 @candle_rt_exception_has()").unwrap();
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
    writeln!(output, "declare i64 @candle_rt_closure_get(ptr, i64)").unwrap();
    writeln!(output, "declare void @candle_rt_closure_set(ptr, i64, i64)").unwrap();
    writeln!(output, "declare void @candle_rt_print_string(ptr)").unwrap();
    writeln!(output, "declare void @candle_rt_print_exception(ptr)").unwrap();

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
    writeln!(output, "declare ptr @candle_array_matmul(ptr, ptr)").unwrap();
    writeln!(output, "declare double @candle_array_parallel_reduce(ptr, ptr, double)").unwrap();
    writeln!(output, "declare ptr @candle_array_parallel_map(ptr, ptr)").unwrap();
    writeln!(output, "declare ptr @candle_array_parallel_map_closure(ptr, ptr)").unwrap();
    writeln!(output, "declare ptr @candle_array_view(ptr, ptr, ptr, i64)").unwrap();
    writeln!(output, "declare i64 @candle_array_size(ptr)").unwrap();
    writeln!(output, "declare i64 @candle_array_ndim(ptr)").unwrap();
    writeln!(output, "declare i64 @candle_array_dtype(ptr)").unwrap();
    writeln!(output, "declare ptr @candle_array_shape(ptr, i32)").unwrap();

    writeln!(output).unwrap();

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

    for function in &module.functions {
        emit_function(&mut output, function, &signatures, &strings)?;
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

fn emit_function(
    output: &mut String,
    function: &Function,
    signatures: &HashMap<&str, &Function>,
    strings: &HashMap<String, usize>,
) -> Result<(), CodegenError> {
    write!(
        output,
        "define {} @{}(",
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
    for (value, ty) in function.value_types.iter().copied().enumerate() {
        if is_gc_reference(ty) {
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
            writeln!(
                output,
                "  call void @candle_rt_gc_add_root(ptr %local{})",
                local.id
            )
            .unwrap();
        }
    }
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
            } else if function.async_resume && function.generator_resume {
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
            for block in &function.blocks {
                writeln!(output, "    i64 {}, label %bb{}", block.id, block.id).unwrap();
            }
        }
        writeln!(output, "  ]").unwrap();
        writeln!(output, "generator_invalid:").unwrap();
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

    for block in &function.blocks {
        writeln!(output, "bb{}:", block.id).unwrap();
        for instruction in &block.instructions {
            emit_instruction(output, instruction, function, signatures, strings)?;
            if let Some(result) = instruction_result(instruction) {
                if is_gc_reference(value_type(function, result)?) {
                    writeln!(
                        output,
                        "  store ptr %v{result}, ptr %rootv{result}, align 8"
                    )
                    .unwrap();
                }
            }
        }
        emit_terminator(output, &block.terminator, function)?;
    }
    writeln!(output, "}}\n").unwrap();
    Ok(())
}

