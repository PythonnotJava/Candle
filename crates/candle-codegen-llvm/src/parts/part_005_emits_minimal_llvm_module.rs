#[cfg(test)]
mod tests {
    use super::*;
    use candle_cir::{BasicBlock, Function, Instruction, Module, Terminator};

    fn int_function(name: &str, instructions: Vec<Instruction>) -> Function {
        Function {
            name: name.into(),
            return_type: CirType::Int,
            async_resume: false,
            is_external: false,
            generator_resume: false,
            generator_close: false,
            generator_dispatch: vec![],
            native_abi: Vec::new(),
            generator_reference_mask: 0,
            parameters: vec![],
            locals: vec![],
            value_types: vec![CirType::Int; instructions.len()],
            blocks: vec![BasicBlock {
                id: 0,
                instructions,
                terminator: Terminator::Return(Some(0)),
            }],
        }
    }

    #[test]
    fn native_build_uses_effective_driver_target() {
        let module = Module {
            types: vec![], statics: vec![], static_initializers: vec![],
            functions: vec![int_function("main", vec![Instruction::ConstInt { result: 0, value: 0 }])],
        };
        let triple = "x86_64-pc-windows-msvc19.41.34123";
        for (release, probes) in [(false, None), (true, None), (true, Some(ProbeMode::Calls))] {
            let ir = emit_native_llvm(&module, "test", release, probes, Some(triple)).unwrap();
            assert_eq!(ir.matches("target triple = ").count(), 1);
            assert!(ir.contains(&format!("target triple = \"{triple}\"")));
        }
        assert!(!emit_llvm(&module, "test").unwrap().contains("target triple"));
        assert!(emit_wasm_llvm(&module, "test", &[]).unwrap()
            .contains("target triple = \"wasm32-unknown-emscripten\""));
    }

    #[test]
    fn only_terminal_array_errors_can_skip_local_roots() {
        let mut f = int_function("__reflect_read", vec![
            Instruction::Load { local: 0, result: 0 },
            Instruction::ConstInt { result: 1, value: 0 },
            Instruction::ArrayGetFlat { result: 2, array: 0, index: 1 },
            Instruction::ExceptionHas { result: 3 },
        ]);
        f.value_types = vec![CirType::Object(42), CirType::Int, CirType::Double, CirType::Bool];
        f.locals.push(Local { name: "array".into(), ty: CirType::Object(42), id: 0, mutable: false });
        f.return_type = CirType::Double;
        f.blocks[0].terminator = Terminator::Branch { condition: 3, then_block: 2, else_block: 1 };
        f.blocks.push(BasicBlock { id: 1, instructions: vec![], terminator: Terminator::Return(Some(2)) });
        f.blocks.push(BasicBlock { id: 2, instructions: vec![], terminator: Terminator::ExceptionReturn });
        assert!(!RootPlan::new(&f, &Default::default()).locals);
        assert!(roots::verified_wrappers(std::slice::from_ref(&f)).is_empty());
        f.blocks[2].terminator = Terminator::Jump(1);
        assert!(RootPlan::new(&f, &Default::default()).locals);
    }

    #[test]
    #[cfg(target_pointer_width = "64")]
    fn native_lists_keep_checks_without_rooting_terminal_accesses() {
        let mut f = int_function("main", vec![
            Instruction::ConstNull { result: 0 },
            Instruction::ConstInt { result: 1, value: -1 },
            Instruction::ListGet { result: 2, object: 0, index: 1 },
            Instruction::ExceptionHas { result: 3 },
        ]);
        f.value_types = vec![CirType::Object(42), CirType::Int, CirType::Int, CirType::Bool];
        f.blocks[0].terminator = Terminator::Branch { condition: 3, then_block: 2, else_block: 1 };
        f.blocks.push(BasicBlock { id: 1, instructions: vec![], terminator: Terminator::Return(Some(2)) });
        f.blocks.push(BasicBlock { id: 2, instructions: vec![], terminator: Terminator::ExceptionReturn });
        assert!(!RootPlan::new(&f, &Default::default()).locals);
        let mut module = Module {
            types: vec![], statics: vec![], static_initializers: vec![], functions: vec![f],
        };
        let native = emit_native_llvm(&module, "test", true, None, None).unwrap();
        assert!(native.contains("icmp ult i64 %v1, %list_len_2"));
        assert!(native.contains("call i64 @candle_rt_list_get(ptr %v0, i64 %v1)"));
        assert!(native.contains("load ptr, ptr %pending_slot"));
        assert!(!native.contains("candle_rt_list_header_v1"));
        let direct = emit_native_release_llvm(&module, "test", None).unwrap();
        assert!(direct.contains("call void @candle_rt_list_header_v1()"));
        assert!(direct.contains("icmp eq i8 %tag, 6"));
        assert!(direct.contains("icmp ult i64 %v1, %list_len_2"));
        assert!(direct.contains("call i64 @candle_rt_list_get(ptr %v0, i64 %v1)"));
        assert!(direct.contains("load ptr, ptr %pending_slot"));
        let debug = emit_native_llvm(&module, "test", false, None, None).unwrap();
        let wasm = emit_wasm_llvm(&module, "test", &[]).unwrap();
        for ir in [debug, wasm] {
            assert!(!ir.contains("candle_rt_list_header_v1"));
            assert!(!ir.contains("candle_rt_list_data"));
            assert!(!ir.contains("candle_rt_exception_slot"));
            assert!(ir.contains("call i64 @candle_rt_list_get(ptr %v0, i64 %v1)"));
        }
        module.functions[0].blocks[2].terminator = Terminator::Jump(1);
        assert!(RootPlan::new(&module.functions[0], &Default::default()).locals);
        let caught = emit_native_llvm(&module, "test", true, None, None).unwrap();
        assert!(caught.contains("call i64 @__candle_list_get(ptr %v0, i64 %v1)"));
    }

    #[test]
    fn list_leaf_requires_a_terminal_exception_edge_in_its_caller() {
        let checked = |name: &str, read: Instruction| {
            let mut f = int_function(name, vec![
                Instruction::ConstNull { result: 0 },
                Instruction::ConstInt { result: 1, value: 0 },
                read, Instruction::ExceptionHas { result: 3 },
            ]);
            f.value_types = vec![CirType::Object(42), CirType::Int, CirType::Int, CirType::Bool];
            f.blocks[0].terminator = Terminator::Branch { condition: 3, then_block: 2, else_block: 1 };
            f.blocks.push(BasicBlock { id: 1, instructions: vec![], terminator: Terminator::Return(Some(2)) });
            f.blocks.push(BasicBlock { id: 2, instructions: vec![], terminator: Terminator::ExceptionReturn });
            f
        };
        let leaf = checked("leaf", Instruction::ListGet { result: 2, object: 0, index: 1 });
        let mut caller = checked("outer", Instruction::Call {
            result: Some(2), function: "leaf".into(), arguments: vec![],
        });
        let wrappers = HashSet::new();
        let guarded = roots::verified_guarded_leaves(std::slice::from_ref(&leaf), &wrappers);
        assert!(RootPlan::new(&caller, &wrappers).locals);
        assert!(!RootPlan::with_guarded_calls(&caller, &wrappers, &guarded).locals);
        caller.blocks[2].terminator = Terminator::Jump(1);
        assert!(RootPlan::with_guarded_calls(&caller, &wrappers, &guarded).locals);
    }

    #[test]
    fn panum_reduction_passes_closure_and_initial_value() {
        let mut f = int_function("main", vec![
            Instruction::ConstInt { result: 0, value: 0 },
            Instruction::ConstNull { result: 1 },
            Instruction::ConstNull { result: 2 },
            Instruction::ConstDouble { result: 3, value: 1.0 },
            Instruction::ArrayParallelReduce { result: 4, array: 1, closure: 2, initial: 3 },
        ]);
        f.value_types = vec![
            CirType::Int, CirType::Object(42), CirType::Function, CirType::Double, CirType::Double,
        ];
        let module = Module {
            types: vec![],
            statics: vec![],
            static_initializers: vec![],
            functions: vec![f],
        };
        let ir = emit_llvm(&module, "panum.candle").unwrap();
        assert!(ir.contains("declare double @candle_array_parallel_reduce_closure(ptr, ptr, double)"));
        assert!(ir.contains("call double @candle_array_parallel_reduce_closure(ptr %v1, ptr %v2, double %v3)"));
    }

    #[test]
    fn numeric_callbacks_elide_root_locks_only_for_verified_math_wrappers() {
        let mut callback = int_function("callback", vec![
            Instruction::Load { local: 0, result: 0 },
            Instruction::ClosureCaptureGet { closure: 0, index: 0, result: 1 },
            Instruction::ConstDouble { result: 2, value: 2.0 },
            Instruction::Binary {
                result: 3, operator: BinaryOperator::Divide, left: 1, right: 2,
            },
            Instruction::Call {
                function: "__reflect_0__sqrt".into(), result: Some(4), arguments: vec![3],
            },
        ]);
        callback.value_types = vec![CirType::Double; 5];
        callback.value_types[0] = CirType::Function;
        callback.locals.push(Local { name: "env".into(), ty: CirType::Function, id: 0, mutable: false });
        callback.return_type = CirType::Double;
        callback.blocks[0].terminator = Terminator::Return(Some(4));
        let mut wrapper = int_function("__reflect_0__sqrt", vec![
            Instruction::ConstDouble { result: 0, value: 1.0 },
            Instruction::Call { function: "mathSqrt".into(), result: Some(1), arguments: vec![0] },
        ]);
        wrapper.value_types = vec![CirType::Double; 2];
        wrapper.return_type = CirType::Double;
        wrapper.blocks[0].terminator = Terminator::Return(Some(1));
        assert!(RootPlan::new(&callback, &HashSet::new()).locals);
        let roots = |wrapper: &Function| {
            RootPlan::new(&callback, &roots::verified_wrappers(std::slice::from_ref(wrapper)))
        };
        assert!(!roots(&wrapper).locals);
        wrapper.blocks[0].instructions.push(Instruction::Call {
            function: "native_collect".into(), result: None, arguments: vec![],
        });
        assert!(roots(&wrapper).locals);
    }

    #[test]
    fn executable_hides_candle_definitions_but_keeps_entry_and_ffi_symbols() {
        let mut external = int_function("native_answer", vec![]);
        external.is_external = true;
        external.blocks.clear();
        let module = Module {
            types: vec![],
            statics: vec![],
            static_initializers: vec![],
            functions: vec![
                int_function("main", vec![Instruction::Call {
                    result: Some(0), function: "native_answer".into(), arguments: vec![],
                }]),
                int_function("unused", vec![Instruction::ConstInt { result: 0, value: 7 }]),
                external,
            ],
        };
        let ir = emit_executable_llvm(&module, "app.candle").unwrap();
        assert!(ir.contains("define i32 @main()"));
        assert!(ir.contains("define internal i64 @candle_main()"));
        assert!(ir.contains("define internal i64 @unused()"));
        assert!(ir.contains("declare i64 @native_answer()"));
        assert!(emit_llvm(&module, "app.candle").unwrap().contains("define i64 @unused()"));
    }

    fn string_reader() -> Function {
        let mut f = int_function("length", vec![
            Instruction::Load { local: 0, result: 0 },
            Instruction::StringLength { result: 1, object: 0 },
        ]);
        f.parameters.push(Parameter { name: "s".into(), ty: CirType::String, local: 0 });
        f.locals.push(Local { name: "s".into(), ty: CirType::String, id: 0, mutable: true });
        f.value_types = vec![CirType::String, CirType::Int];
        f.blocks[0].terminator = Terminator::Return(Some(1));
        f
    }

    #[test]
    fn only_proven_safe_integer_divisors_elide_callback_roots() {
        use BinaryOperator::{Divide, FloorDivide, Remainder};
        let operations = [
            Instruction::Binary { result: 2, operator: Divide, left: 0, right: 1 },
            Instruction::Binary { result: 2, operator: FloorDivide, left: 0, right: 1 },
            Instruction::Binary { result: 2, operator: Remainder, left: 0, right: 1 },
            Instruction::CheckedIntDivide { result: 2, left: 0, right: 1 },
            Instruction::CheckedIntRemainder { result: 2, left: 0, right: 1 },
        ];
        for operation in operations {
            for (divisor, needs_roots) in [
                (Some(8), false), (Some(1), false), (Some(-2), false),
                (Some(0), true), (Some(-1), true), (None, true),
            ] {
                let rhs = match divisor {
                    Some(value) => Instruction::ConstInt { result: 1, value },
                    None => Instruction::Load { result: 1, local: 0 },
                };
                let f = int_function("mapper", vec![
                    Instruction::ConstInt { result: 0, value: i64::MIN }, rhs, operation.clone(),
                ]);
                let plan = RootPlan::new(&f, &HashSet::new());
                assert_eq!(plan.locals, needs_roots, "{operation:?}, divisor {divisor:?}");
            }
        }
    }

    #[test]
    fn non_allocating_leaf_elides_shadow_stack_but_checked_arithmetic_does_not() {
        let mut f = string_reader();
        let plan = RootPlan::new(&f, &HashSet::new());
        assert!(!plan.locals && !plan.values[0]);
        f.value_types.push(CirType::Int);
        f.blocks[0].instructions.push(Instruction::Binary {
            result: 2, left: 1, right: 1, operator: BinaryOperator::Divide,
        });
        let plan = RootPlan::new(&f, &HashSet::new());
        assert!(plan.locals && !plan.values[0]);
    }

    #[test]
    fn external_call_retains_parameter_and_field_value_roots() {
        let mut reader = string_reader();
        reader.parameters[0].ty = CirType::Object(14);
        reader.locals[0].ty = CirType::Object(14);
        reader.value_types = vec![CirType::Object(14), CirType::String, CirType::Int];
        reader.blocks[0].instructions = vec![
            Instruction::Load { local: 0, result: 0 },
            Instruction::FieldGet { object: 0, result: 1, index: 0 },
            Instruction::Call {
                result: None, function: "native_collect".into(), arguments: vec![],
            },
            Instruction::StringLength { result: 2, object: 1 },
        ];
        reader.blocks[0].terminator = Terminator::Return(Some(2));
        let mut external = int_function("native_collect", vec![]);
        external.return_type = CirType::Void;
        external.is_external = true;
        external.blocks.clear();
        let module = Module {
            types: vec![], statics: vec![], static_initializers: vec![],
            functions: vec![reader, external],
        };
        let ir = emit_executable_llvm(&module, "ffi.candle").unwrap();
        let call = ir.find("call void @native_collect()").unwrap();
        assert!(ir[..call].contains("call void @candle_rt_gc_add_root(ptr %local0)"));
        assert!(ir[..call].contains("store ptr %v1, ptr %rootv1"));
        assert!(ir[call..].contains("call void @candle_rt_gc_remove_root(ptr %rootv1)"));
        assert!(ir[call..].contains("call void @candle_rt_gc_remove_root(ptr %local0)"));
        assert!(!ir.contains("%rootv0"));
    }

    #[test]
    fn reassigning_parameter_preserves_previous_value_across_allocation() {
        let mut f = string_reader();
        f.value_types.push(CirType::String);
        f.blocks[0].instructions.insert(1, Instruction::ConstString {
            result: 2, value: "new".into(),
        });
        let plan = RootPlan::new(&f, &HashSet::new());
        assert!(plan.locals && !plan.values[0] && plan.values[2]);
        f.blocks[0].instructions.insert(2, Instruction::Store { local: 0, value: 2 });
        f.value_types.push(CirType::String);
        f.blocks[0].instructions.insert(3, Instruction::ConstString {
            result: 3, value: "collect".into(),
        });
        let module = Module {
            types: vec![], statics: vec![], static_initializers: vec![], functions: vec![f],
        };
        let ir = emit_executable_llvm(&module, "store.candle").unwrap();
        assert!(ir.contains("call void @candle_rt_gc_add_root(ptr %rootv0)"));
        assert!(ir.contains("store ptr %v0, ptr %rootv0"));
        let cleanup = |slot: &str| ir.find(&format!("call void @candle_rt_gc_remove_root(ptr %{slot})")).unwrap();
        assert!(cleanup("local0") < cleanup("rootv3"));
        assert!(cleanup("rootv3") < cleanup("rootv0"));
        #[cfg(target_pointer_width = "64")]
        {
            let batched = emit_native_release_llvm(&module, "store.candle", None).unwrap();
            assert!(batched.contains("call void @candle_rt_gc_add_frame(ptr %root_frame, i64 4)"));
            assert!(batched.contains("call void @candle_rt_gc_remove_frame(ptr %root_frame, i64 4)"));
            assert!(batched.contains("store ptr %v0, ptr %rootv0"));
            assert!(!batched.contains("call void @candle_rt_gc_add_root(ptr %rootv0)"));
        }
    }

    #[test]
    fn guarded_division_and_masked_shifts_preserve_integer_semantics() {
        let mut instructions = vec![
            Instruction::ConstInt { result: 0, value: i64::MIN },
            Instruction::ConstInt { result: 1, value: -1 },
            Instruction::CheckedIntDivide { result: 2, left: 0, right: 1 },
            Instruction::CheckedIntRemainder { result: 3, left: 0, right: 1 },
        ];
        for operator in [
            BinaryOperator::FloorDivide,
            BinaryOperator::ShiftLeft,
            BinaryOperator::ShiftRight,
            BinaryOperator::UnsignedShiftRight,
        ] {
            instructions.push(Instruction::Binary {
                result: instructions.len() as ValueId,
                operator,
                left: 0,
                right: 1,
            });
        }
        let module = Module {
            types: vec![],
            statics: vec![],
            static_initializers: vec![],
            functions: vec![int_function("ops", instructions)],
        };
        let llvm = emit_llvm(&module, "ops.candle").unwrap();
        for op in ["divide", "remainder", "floordiv"] {
            assert!(llvm.contains(&format!("call i64 @.candle.int.{op}(")));
            assert!(llvm.contains(&format!("call i64 @candle_rt_int_{op}(")));
        }
        assert_eq!(llvm.matches("%bad = or i1 %zero, %overflow").count(), 3);
        for (result, shift) in [(5, "shl"), (6, "ashr"), (7, "lshr")] {
            assert!(llvm.contains(&format!("%shift_{result} = and i64 %v1, 63")));
            assert!(llvm.contains(&format!("{shift} i64 %v0, %shift_{result}")));
        }
    }

    #[test]
    fn forward_external_call_does_not_hide_its_declaration() {
        let caller = int_function("caller", vec![Instruction::Call {
            result: Some(0),
            function: "external".into(),
            arguments: vec![],
        }]);
        let mut external = int_function("external", vec![]);
        external.is_external = true;
        external.blocks.clear();
        let module = Module {
            types: vec![],
            statics: vec![],
            static_initializers: vec![],
            functions: vec![caller, external],
        };
        let llvm = emit_llvm(&module, "extern.candle").unwrap();
        assert_eq!(llvm.matches("declare i64 @external()").count(), 1);
    }

    #[test]
    fn phi_after_indirect_call_uses_the_guard_continuation() {
        let mut function = int_function("choose", vec![]);
        function.blocks[0].instructions = vec![
            Instruction::CallIndirect {
                result: Some(3),
                callee: 2,
                return_type: CirType::Int,
                parameter_types: vec![CirType::Ptr],
                arguments: vec![],
            },
            Instruction::ConstInt { result: 4, value: 1 },
        ];
        assert_eq!(phi_predecessor(&function, 0).unwrap(), "closure_call_2");
    }

    #[test]
    fn saves_each_local_once_per_suspension_point() {
        let mut function = int_function("await_twice", vec![]);
        function.async_resume = true;
        function.locals.push(Local {
            id: 0,
            name: "x".into(),
            ty: CirType::Double,
            mutable: true,
        });
        let mut output = String::new();
        for id in [0, 2] {
            let block = BasicBlock {
                id,
                instructions: vec![],
                terminator: Terminator::AsyncSuspend {
                    owner: 0,
                    awaited: 1,
                    resume_block: id + 1,
                },
            };
            emit_terminator(&mut output, &block, &function, &RootPlan::new(&function, &HashSet::new())).unwrap();
            assert!(output.contains(&format!("%frame_local_{id}_0 = load double")));
            assert!(output.contains(&format!("%frame_bits_{id}_0 = bitcast double")));
        }
    }

    #[test]
    fn emits_minimal_llvm_module() {
        let module = Module {
            types: vec![],
            statics: vec![],
            static_initializers: vec![],
            functions: vec![int_function("main", vec![Instruction::ConstInt { result: 0, value: 0 }])],
        };
        let llvm = emit_llvm(&module, "test.candle").unwrap();
        assert!(llvm.contains("define i64 @candle_main()"));
        assert!(llvm.contains("define i32 @main()"));
    }

    #[test]
    fn emits_parallel_runtime_failure_branches() {
        let module = Module {
            types: vec![],
            statics: vec![],
            static_initializers: vec![],
            functions: vec![Function {
                name: "main".into(),
                return_type: CirType::Int,
                async_resume: false,
                is_external: false,
                generator_resume: false,
                generator_close: false,
                generator_dispatch: vec![],
                native_abi: Vec::new(),
                generator_reference_mask: 0,
                parameters: vec![],
                locals: vec![],
                value_types: vec![CirType::Int, CirType::Int],
                blocks: vec![BasicBlock {
                    id: 0,
                    instructions: vec![
                        Instruction::ConstInt {
                            result: 0,
                            value: 0,
                        },
                        Instruction::ConstInt {
                            result: 1,
                            value: 8,
                        },
                        Instruction::ParallelRun {
                            id: 0,
                            dependencies: Vec::new(),
                            tasks: vec![
                                candle_cir::ParallelTaskCall {
                                    function: "task_a".into(),
                                    closure: None,
                                },
                                candle_cir::ParallelTaskCall {
                                    function: "task_b".into(),
                                    closure: None,
                                },
                            ],
                        },
                        Instruction::ParallelForRun {
                            closure: None,
                            id: 1,
                            function: "loop_task".into(),
                            start: 0,
                            end: 1,
                            reduction_local: None,
                            reduction: None,
                        },
                    ],
                    terminator: Terminator::Return(Some(0)),
                }],
            }],
        };
        let llvm = emit_llvm(&module, "parallel.candle").unwrap();
        assert!(llvm.contains("declare void @candle_rt_parallel_abort() noreturn"));
        assert!(llvm.contains("br i1 %parallel_ok_0"));
        assert!(llvm.contains("parallel_failed_0:"));
        assert!(llvm.contains("br i1 %parallel_for_ok_1"));
        assert!(llvm.contains("parallel_for_failed_1:"));
        let entry = llvm.split_once("bb0:").unwrap().0;
        assert!(entry.contains("%parallel_tasks_0 = alloca"));
        assert!(entry.contains("%parallel_envs_0 = alloca"));
        assert_eq!(
            llvm.matches("call void @candle_rt_parallel_abort()")
                .count(),
            2
        );
    }

    #[test]
    fn emits_worker_local_parallel_for_reduction() {
        let module = Module {
            types: vec![],
            statics: vec![],
            static_initializers: vec![],
            functions: vec![Function {
                name: "main".into(),
                return_type: CirType::Int,
                async_resume: false,
                is_external: false,
                generator_resume: false,
                generator_close: false,
                generator_dispatch: vec![],
                native_abi: Vec::new(),
                generator_reference_mask: 0,
                parameters: vec![],
                locals: vec![candle_cir::Local {
                    id: 0,
                    name: "total".into(),
                    ty: CirType::Int,
                    mutable: true,
                }],
                value_types: vec![CirType::Int, CirType::Int],
                blocks: vec![BasicBlock {
                    id: 0,
                    instructions: vec![
                        Instruction::ConstInt {
                            result: 0,
                            value: 0,
                        },
                        Instruction::Store { local: 0, value: 0 },
                        Instruction::ConstInt {
                            result: 1,
                            value: 100,
                        },
                        Instruction::ParallelForRun {
                            closure: None,
                            id: 2,
                            function: "sum_task".into(),
                            start: 0,
                            end: 1,
                            reduction_local: Some(0),
                            reduction: None,
                        },
                    ],
                    terminator: Terminator::Return(Some(0)),
                }],
            }],
        };
        let llvm = emit_llvm(&module, "reduction.candle").unwrap();
        assert!(llvm.contains("@candle_rt_parallel_for_reduce_add"));
        assert!(llvm.split_once("bb0:").unwrap().0.contains("%parallel_reduce_slot_2 = alloca"));
        assert!(llvm.contains("%parallel_reduce_total_2 = add i64"));
        assert!(llvm.contains("store i64 %parallel_reduce_total_2, ptr %local0"));
    }

    #[test]
    fn emits_native_sync_generator_resume_dispatch_and_frame_operations() {
        let module = Module {
            types: vec![],
            statics: vec![],
            static_initializers: vec![],
            functions: vec![
                Function {
                    name: "values".into(),
                    return_type: CirType::Object(40),
                    async_resume: false,
                    is_external: false,
                    generator_resume: false,
                    generator_close: false,
                    generator_dispatch: vec![],
                    native_abi: Vec::new(),
                    generator_reference_mask: 0,
                    parameters: vec![],
                    locals: vec![],
                    value_types: vec![CirType::Object(40)],
                    blocks: vec![BasicBlock {
                        id: 0,
                        instructions: vec![Instruction::GeneratorNew {
                            result: 0,
                            type_id: 40,
                            resume_function: "values__move_next".into(),
                            close_function: "values__close".into(),
                            slot_count: 0,
                            reference_mask: 0,
                        }],
                        terminator: Terminator::Return(Some(0)),
                    }],
                },
                Function {
                    name: "values__move_next".into(),
                    return_type: CirType::Bool,
                    async_resume: false,
                    is_external: false,
                    generator_resume: true,
                    generator_close: false,
                    generator_dispatch: vec![],
                    native_abi: Vec::new(),
                    generator_reference_mask: 0,
                    parameters: vec![candle_cir::Parameter {
                        name: "__generator".into(),
                        ty: CirType::Ptr,
                        local: 0,
                    }],
                    locals: vec![],
                    value_types: vec![CirType::Int],
                    blocks: vec![
                        BasicBlock {
                            id: 0,
                            instructions: vec![Instruction::ConstInt {
                                result: 0,
                                value: 1,
                            }],
                            terminator: Terminator::GeneratorYield {
                                value: 0,
                                resume_block: 1,
                            },
                        },
                        BasicBlock {
                            id: 1,
                            instructions: vec![],
                            terminator: Terminator::Jump(2),
                        },
                        BasicBlock {
                            id: 2,
                            instructions: vec![],
                            terminator: Terminator::GeneratorComplete,
                        },
                    ],
                },
            ],
        };
        let llvm = emit_llvm(&module, "generator.candle").unwrap();
        assert!(llvm.contains("@candle_rt_generator_new"));
        assert!(llvm.contains("ptr @values__close"));
        assert!(llvm.contains("define i1 @values__move_next(ptr %arg0)"));
        assert!(llvm.contains("switch i64 %generator_state"));
        assert!(llvm.contains("i64 1, label %bb1"));
        assert!(!llvm.contains("i64 2, label %bb2"));
        assert!(llvm.contains("@candle_rt_generator_yield"));
        assert!(llvm.contains("@candle_rt_generator_complete"));
    }
    #[test]
    fn emits_async_main_scheduler_driver() {
        let module = Module {
            types: vec![],
            statics: vec![],
            static_initializers: vec![],
            functions: vec![
                Function {
                    name: "main".into(),
                    return_type: CirType::Object(40),
                    async_resume: false,
                    is_external: false,
                    generator_resume: false,
                    generator_close: false,
                    generator_dispatch: vec![],
                    native_abi: Vec::new(),
                    generator_reference_mask: 0,
                    parameters: vec![],
                    locals: vec![],
                    value_types: vec![CirType::Object(40)],
                    blocks: vec![BasicBlock {
                        id: 0,
                        instructions: vec![
                            Instruction::AsyncFutureNew {
                                result: 0,
                                type_id: 40,
                                resume_function: "main__resume".into(),
                                slot_count: 1,
                                reference_mask: 1,
                            },
                            Instruction::AsyncSchedule { future: 0 },
                        ],
                        terminator: Terminator::Return(Some(0)),
                    }],
                },
                Function {
                    name: "main__resume".into(),
                    return_type: CirType::Void,
                    async_resume: true,
                    is_external: false,
                    generator_resume: false,
                    generator_close: false,
                    generator_dispatch: vec![],
                    native_abi: Vec::new(),
                    generator_reference_mask: 1,
                    parameters: vec![candle_cir::Parameter {
                        name: "__future".into(),
                        ty: CirType::Ptr,
                        local: 0,
                    }],
                    locals: vec![candle_cir::Local {
                        id: 0,
                        name: "__future".into(),
                        ty: CirType::Ptr,
                        mutable: false,
                    }],
                    value_types: vec![CirType::Ptr, CirType::Int],
                    blocks: vec![BasicBlock {
                        id: 0,
                        instructions: vec![
                            Instruction::Load {
                                result: 0,
                                local: 0,
                            },
                            Instruction::ConstInt {
                                result: 1,
                                value: 42,
                            },
                        ],
                        terminator: Terminator::AsyncComplete {
                            owner: 0,
                            value: Some(1),
                            value_type: CirType::Int,
                        },
                    }],
                },
            ],
        };
        let llvm = emit_llvm(&module, "async-main.candle").unwrap();
        assert!(llvm.contains("define ptr @candle_main()"));
        assert!(llvm.contains("define void @main__resume(ptr %arg0)"));
        assert!(llvm.contains("store ptr %arg0, ptr %local0, align 8"));
        assert!(llvm.contains("%main_future = call ptr @candle_main()"));
        assert!(llvm.contains("call i64 @candle_rt_scheduler_run()"));
        assert!(llvm.contains("call i64 @candle_rt_future_state(ptr %main_future)"));
        assert!(llvm.contains("call i64 @candle_rt_future_value(ptr %main_future)"));
        let resume = llvm
            .split("define void @main__resume")
            .nth(1)
            .expect("async resume emitted");
        assert!(resume.contains("call void @candle_rt_gc_remove_root(ptr %rootv0)"));
        assert!(resume.contains("call void @candle_rt_gc_remove_root(ptr %local0)"));
        let complete = resume
            .find("call i1 @candle_rt_future_complete")
            .expect("async complete emitted");
        let cleanup = resume[complete..]
            .find("call void @candle_rt_gc_remove_root")
            .expect("async complete cleans roots");
        let ret = resume[complete..]
            .find("ret void")
            .expect("async complete returns");
        assert!(cleanup < ret);
    }

    #[test]
    fn registers_reference_static_globals_as_gc_roots() {
        let module = Module {
            types: vec![],
            statics: vec![
                candle_cir::StaticField {
                    name: "text".into(),
                    ty: CirType::String,
                },
                candle_cir::StaticField {
                    name: "count".into(),
                    ty: CirType::Int,
                },
            ],
            static_initializers: vec![],
            functions: vec![Function {
                name: "main".into(),
                return_type: CirType::Int,
                async_resume: false,
                is_external: false,
                generator_resume: false,
                generator_close: false,
                generator_dispatch: vec![],
                native_abi: Vec::new(),
                generator_reference_mask: 0,
                parameters: vec![],
                locals: vec![],
                value_types: vec![CirType::Int],
                blocks: vec![BasicBlock {
                    id: 0,
                    instructions: vec![Instruction::ConstInt {
                        result: 0,
                        value: 0,
                    }],
                    terminator: Terminator::Return(Some(0)),
                }],
            }],
        };
        let llvm = emit_llvm(&module, "static-root.candle").unwrap();
        assert!(llvm.contains("call void @candle_rt_gc_add_root(ptr @text)"));
        assert!(!llvm.contains("call void @candle_rt_gc_add_root(ptr @count)"));
        let root = llvm
            .find("call void @candle_rt_gc_add_root(ptr @text)")
            .unwrap();
        let main_call = llvm.find("%candle_exit = call i64 @candle_main()").unwrap();
        assert!(root < main_call);
    }

    #[test]
    fn async_and_stream_exit_paths_cleanup_shadow_roots() {
        fn resume_function(name: &str, terminator: Terminator, stream: bool) -> Function {
            Function {
                name: name.into(),
                return_type: CirType::Void,
                async_resume: true,
                is_external: false,
                generator_resume: stream,
                generator_close: false,
                generator_dispatch: vec![],
                native_abi: Vec::new(),
                generator_reference_mask: 1,
                parameters: vec![candle_cir::Parameter {
                    name: if stream {
                        "__stream".into()
                    } else {
                        "__future".into()
                    },
                    ty: CirType::Ptr,
                    local: 0,
                }],
                locals: vec![candle_cir::Local {
                    id: 0,
                    name: if stream {
                        "__stream".into()
                    } else {
                        "__future".into()
                    },
                    ty: CirType::Ptr,
                    mutable: false,
                }],
                value_types: vec![CirType::Ptr, CirType::Ptr, CirType::Int],
                blocks: vec![BasicBlock {
                    id: 0,
                    instructions: vec![
                        Instruction::Load {
                            result: 0,
                            local: 0,
                        },
                        Instruction::ConstNull { result: 1 },
                        Instruction::ConstInt {
                            result: 2,
                            value: 1,
                        },
                    ],
                    terminator,
                }],
            }
        }
        let functions = vec![
            resume_function(
                "async_suspend",
                Terminator::AsyncSuspend {
                    owner: 0,
                    awaited: 1,
                    resume_block: 1,
                },
                false,
            ),
            resume_function(
                "async_fail",
                Terminator::AsyncFail { owner: 0, error: 1 },
                false,
            ),
            resume_function(
                "stream_suspend",
                Terminator::StreamSuspend {
                    owner: 0,
                    awaited: 1,
                    resume_block: 1,
                },
                true,
            ),
            resume_function(
                "stream_yield",
                Terminator::StreamYield {
                    owner: 0,
                    value: 2,
                    value_type: CirType::Int,
                    resume_block: 1,
                },
                true,
            ),
            resume_function(
                "stream_complete",
                Terminator::StreamComplete { owner: 0 },
                true,
            ),
            resume_function(
                "stream_fail",
                Terminator::StreamFail { owner: 0, error: 1 },
                true,
            ),
        ];
        let module = Module {
            types: vec![],
            statics: vec![],
            static_initializers: vec![],
            functions,
        };
        let llvm = emit_llvm(&module, "root-cleanup.candle").unwrap();
        for name in [
            "async_suspend",
            "async_fail",
            "stream_suspend",
            "stream_yield",
            "stream_complete",
            "stream_fail",
        ] {
            let body = llvm
                .split(&format!("define void @{name}"))
                .nth(1)
                .unwrap_or_else(|| panic!("missing {name}"));
            let body = body
                .split(
                    "}
",
                )
                .next()
                .expect("function body");
            let (dispatch, body) = body.split_once("bb0:").unwrap();
            let invalid = dispatch.split_once("generator_invalid:").unwrap().1;
            assert!(invalid.contains("@candle_rt_gc_remove_root(ptr %rootv0)"));
            assert!(invalid.contains("@candle_rt_gc_remove_root(ptr %local0)"));
            assert!(
                body.contains("call void @candle_rt_gc_remove_root(ptr %rootv0)"),
                "{name} must remove SSA root"
            );
            assert!(
                body.contains("call void @candle_rt_gc_remove_root(ptr %local0)"),
                "{name} must remove local root"
            );
            let cleanup = body
                .rfind("call void @candle_rt_gc_remove_root")
                .expect("cleanup emitted");
            let ret = body.rfind("ret void").expect("return emitted");
            assert!(cleanup < ret, "{name} cleanup must precede return");
        }
    }
}
