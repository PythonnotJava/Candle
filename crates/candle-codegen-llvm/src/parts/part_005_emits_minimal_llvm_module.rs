#[cfg(test)]
mod tests {
    use super::*;
    use candle_cir::{BasicBlock, Function, Instruction, Module, Terminator};

    #[test]
    fn emits_minimal_llvm_module() {
        let module = Module {
            types: vec![],
            statics: vec![],
            static_initializers: vec![],
            functions: vec![Function {
                name: "main".into(),
                return_type: CirType::Int,
                async_resume: false,
                generator_resume: false,
                generator_close: false,
                generator_dispatch: vec![],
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
                generator_resume: false,
                generator_close: false,
                generator_dispatch: vec![],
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
                            functions: vec!["task_a".into(), "task_b".into()],
                        },
                        Instruction::ParallelForRun {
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
                generator_resume: false,
                generator_close: false,
                generator_dispatch: vec![],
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
        assert!(llvm.contains("%parallel_reduce_slot_2"));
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
                    generator_resume: false,
                    generator_close: false,
                    generator_dispatch: vec![],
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
                    generator_resume: true,
                    generator_close: false,
                    generator_dispatch: vec![],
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
                    generator_resume: false,
                    generator_close: false,
                    generator_dispatch: vec![],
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
                    generator_resume: false,
                    generator_close: false,
                    generator_dispatch: vec![],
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
                generator_resume: false,
                generator_close: false,
                generator_dispatch: vec![],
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
                generator_resume: stream,
                generator_close: false,
                generator_dispatch: vec![],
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
