use super::lower::generator_reference_mask;
use super::*;
use candle_bind::bind_calls;
use candle_generics::monomorphize;
use candle_lambda::lift_lambdas;
use candle_lexer::lex;
use candle_parser::parse;
use candle_semantic::check;
use candle_source::FileId;

fn lower_source_result(source: &str) -> Result<Module, LowerError> {
    let lexed = lex(FileId(0), source);
    let parsed = parse(source, &lexed.tokens);
    let unit = parsed.unit.unwrap();
    assert!(
        check(&unit).diagnostics.is_empty(),
        "{:?}",
        check(&unit).diagnostics
    );
    let unit = monomorphize(&unit).unwrap();
    let unit = lift_lambdas(&unit).unwrap();
    let unit = monomorphize(&unit).unwrap();
    let unit = bind_calls(&unit).unwrap();
    lower(&unit)
}

fn lower_source(source: &str) -> Module {
    let lexed = lex(FileId(0), source);
    let parsed = parse(source, &lexed.tokens);
    let unit = parsed.unit.unwrap();
    assert!(
        check(&unit).diagnostics.is_empty(),
        "{:?}",
        check(&unit).diagnostics
    );
    let unit = monomorphize(&unit).unwrap();
    let unit = lift_lambdas(&unit).unwrap();
    let unit = monomorphize(&unit).unwrap();
    let unit = bind_calls(&unit).unwrap();
    lower(&unit).unwrap()
}

#[test]
fn rejects_parallel_tasks_that_capture_outer_locals() {
    let error = lower_source_result(
        r#"
int main() {
    int outer = 42;
    parallel { section { print(outer); } }
    return 0;
}
"#,
    )
    .unwrap_err();
    assert_eq!(
        error.message,
        "native parallel task cannot capture outer local `outer`"
    );
}

#[test]
fn lowers_capture_free_parallel_sections_and_canonical_for() {
    let module = lower_source(
        r#"
void work(int value) { if (value == -1) { print(value); } }
int main() {
    parallel { section { work(1); } section { work(2); } }
    parallel for (int i = 0; i < 8; i++) { work(i); }
    return 0;
}
"#,
    );
    let main = module
        .functions
        .iter()
        .find(|function| function.name == "main")
        .unwrap();
    assert!(main.blocks.iter().flat_map(|block| &block.instructions).any(
            |instruction| matches!(instruction, Instruction::ParallelRun { functions, .. } if functions.len() == 2)
        ));
    assert!(
        main.blocks
            .iter()
            .flat_map(|block| &block.instructions)
            .any(|instruction| matches!(
                instruction,
                Instruction::ParallelForRun {
                    reduction_local: None,
                    reduction: None,
                    ..
                }
            ))
    );

    let reduced = lower_source(
        r#"
int main() {
    int total = 0;
    parallel for (int i = 0; i < 10; i++) { total += i + 1; }
    return total;
}
"#,
    );
    let main = reduced
        .functions
        .iter()
        .find(|function| function.name == "main")
        .unwrap();
    assert!(
        main.blocks
            .iter()
            .flat_map(|block| &block.instructions)
            .any(|instruction| matches!(
                instruction,
                Instruction::ParallelForRun {
                    reduction_local: Some(_),
                    reduction: Some(crate::ParallelReductionOp::Add),
                    ..
                }
            ))
    );
    let task = reduced
        .functions
        .iter()
        .find(|function| function.name.starts_with("__parallel_for_task_"))
        .unwrap();
    assert_eq!(task.return_type, CirType::Int);
}

#[test]
fn lowers_factorial_to_typed_control_flow_ir() {
    let module = lower_source(
        "int factorial(int value) { if (value <= 1) { return 1; } return value * factorial(value - 1); } int main() { alias result = factorial(5); print(result); return 0; }",
    );
    let text = format_module(&module);
    assert!(text.contains("func @factorial"));
    assert!(text.contains("Branch"));
    assert!(text.contains("Call"));
    assert_eq!(module.functions[0].value_types[2], CirType::Bool);
}

#[test]
fn lowers_short_circuit_with_phi_and_branches() {
    let module = lower_source("int main() { bool value = false && true; print(value); return 0; }");
    let function = &module.functions[0];
    assert!(function.blocks.len() >= 4);
    assert!(
        function
            .blocks
            .iter()
            .flat_map(|block| &block.instructions)
            .any(|instruction| matches!(instruction, Instruction::Phi { .. }))
    );
}

#[test]
fn inserts_int_to_double_conversion() {
    let module = lower_source("int main() { double value = 1 + 2.5; print(value); return 0; }");
    assert!(
        module.functions[0]
            .blocks
            .iter()
            .flat_map(|block| &block.instructions)
            .any(|instruction| matches!(instruction, Instruction::IntToDouble { .. }))
    );
}

#[test]
fn lowers_sync_generator_to_constructor_and_resume_state_machine() {
    let module = lower_source(
        r#"
Iterable<int> values(int count) sync* {
    int offset = 10;
    for (int i = 0; i < count; i++) {
        yield offset + i;
    }
}
int main() {
    int sum = 0;
    for (int value in values(4)) {
        sum += value;
    }
    return sum;
}
"#,
    );

    let constructor = module
        .functions
        .iter()
        .find(|function| function.name == "values")
        .unwrap();
    let resume = module
        .functions
        .iter()
        .find(|function| function.name == "values__move_next")
        .unwrap();
    assert!(!constructor.generator_resume);
    assert!(resume.generator_resume);
    assert!(
        constructor
            .blocks
            .iter()
            .flat_map(|block| &block.instructions)
            .any(|instruction| matches!(instruction, Instruction::GeneratorNew { .. }))
    );
    assert!(
        resume
            .blocks
            .iter()
            .any(|block| matches!(block.terminator, Terminator::GeneratorYield { .. }))
    );

    let main = module
        .functions
        .iter()
        .find(|function| function.name == "main")
        .unwrap();
    assert!(
        main.blocks
            .iter()
            .flat_map(|block| &block.instructions)
            .any(|instruction| matches!(instruction, Instruction::GeneratorMoveNext { .. }))
    );
    assert!(
        main.blocks
            .iter()
            .flat_map(|block| &block.instructions)
            .any(|instruction| matches!(instruction, Instruction::GeneratorCurrent { .. }))
    );
}

#[test]
fn lowers_generator_try_final_across_yield_and_return() {
    let module = lower_source(
        r#"
Iterable<int> values() sync* {
    try {
        yield 1;
        return;
    } final {
        print("closed");
    }
}
int main() {
    for (int value in values()) { print(value); }
    return 0;
}
"#,
    );
    let resume = module
        .functions
        .iter()
        .find(|function| function.name == "values__move_next")
        .unwrap();
    let yield_block = resume
        .blocks
        .iter()
        .find(|block| matches!(block.terminator, Terminator::GeneratorYield { .. }))
        .unwrap();
    let Terminator::GeneratorYield { resume_block, .. } = yield_block.terminator else {
        unreachable!();
    };
    let resumed = resume
        .blocks
        .iter()
        .find(|block| block.id == resume_block)
        .unwrap();
    assert!(resumed.instructions.iter().any(|instruction| {
        matches!(instruction, Instruction::Call { function, .. } if function == "print")
    }));
    assert!(matches!(resumed.terminator, Terminator::GeneratorComplete));
}

#[test]
fn lowers_native_generator_close_dispatch_and_for_in_break_cleanup() {
    let module = lower_source(
        r#"
Iterable<int> values() sync* {
    try {
        yield 1;
        print("should-not-run");
        yield 2;
    } final {
        print("closed");
    }
}
int main() {
    for (int value in values()) {
        break;
    }
    return 0;
}
"#,
    );
    let close = module
        .functions
        .iter()
        .find(|function| function.name == "values__close")
        .unwrap();
    assert!(close.generator_close);
    assert!(
        close
            .generator_dispatch
            .iter()
            .any(|(state, _)| *state == 0)
    );
    assert!(close.generator_dispatch.iter().any(|(state, _)| *state > 0));
    assert!(close
            .blocks
            .iter()
            .flat_map(|block| &block.instructions)
            .any(|instruction| matches!(instruction, Instruction::Call { function, .. } if function == "print")));

    let main = module
        .functions
        .iter()
        .find(|function| function.name == "main")
        .unwrap();
    assert!(
        main.blocks
            .iter()
            .flat_map(|block| &block.instructions)
            .any(|instruction| matches!(instruction, Instruction::GeneratorClose { .. }))
    );
}

#[test]
fn lowers_sync_generator_lambda_with_capture() {
    let module = lower_source(
        r#"
int main() {
    int offset = 40;
    final makeValues = lambda (int count) sync* {
        for (int i = 0; i < count; i++) {
            yield offset + i;
        }
    };
    int sum = 0;
    for (int value in makeValues(3)) {
        sum += value;
    }
    return sum;
}
"#,
    );
    let constructor = module
        .functions
        .iter()
        .find(|function| {
            function.name.starts_with("__candle_lambda_")
                && !function.name.ends_with("__move_next")
                && !function.name.ends_with("__close")
        })
        .unwrap();
    let resume_name = format!("{}__move_next", constructor.name);
    let resume = module
        .functions
        .iter()
        .find(|function| function.name == resume_name)
        .unwrap();
    assert!(
        constructor
            .parameters
            .iter()
            .any(|parameter| parameter.name == "__closure")
    );
    assert!(resume.generator_resume);
    assert!(
        resume
            .blocks
            .iter()
            .any(|block| matches!(block.terminator, Terminator::GeneratorYield { .. }))
    );
    assert_ne!(resume.generator_reference_mask & 1, 0);
}

#[test]
fn generator_frame_marks_function_locals_as_gc_references() {
    let locals = vec![Local {
        id: 3,
        name: "callback".into(),
        ty: CirType::Function,
        mutable: false,
    }];
    assert_eq!(generator_reference_mask(&locals), 1 << 3);
}

#[test]
fn lowers_sync_generator_instance_methods() {
    let module = lower_source(
        r#"
class Counter {
    final int start;
    Counter(this.start);
    Iterable<int> values(int count) sync* {
        for (int i = 0; i < count; i++) {
            yield this.start + i;
        }
    }
}
int main() {
    Counter counter = Counter(40);
    int sum = 0;
    for (int value in counter.values(3)) {
        sum += value;
    }
    return sum;
}
"#,
    );
    let constructor = module
        .functions
        .iter()
        .find(|function| function.name == "Counter__values")
        .unwrap();
    let resume = module
        .functions
        .iter()
        .find(|function| function.name == "Counter__values__move_next")
        .unwrap();
    assert!(!constructor.generator_resume);
    assert!(resume.generator_resume);
    assert!(
        constructor
            .parameters
            .iter()
            .any(|parameter| parameter.name == "this")
    );
}

#[test]
fn await_failure_unwinds_inner_finally_before_outer_catch() {
    let module = lower_source(
        r#"
Future<int> failAsync() async { throw "boom"; }
Future<int> recover() async {
    int result = 0;
    try {
        try {
            int value = await failAsync();
            result = value;
        } final {
            result += 1;
        }
    } catch (error) {
        result += 40;
    } final {
        result += 1;
    }
    return result;
}
int main() { return 0; }
"#,
    );
    let resume = module
        .functions
        .iter()
        .find(|function| function.name == "recover__resume")
        .unwrap();
    let add_count = resume
        .blocks
        .iter()
        .flat_map(|block| &block.instructions)
        .filter(|instruction| {
            matches!(
                instruction,
                Instruction::Binary {
                    operator: BinaryOperator::Add,
                    ..
                }
            )
        })
        .count();
    assert!(
        add_count >= 3,
        "inner finally, catch, and outer finally must all lower"
    );
    assert!(
        resume
            .blocks
            .iter()
            .flat_map(|block| &block.instructions)
            .any(|instruction| matches!(instruction, Instruction::ExceptionTake { .. }))
    );
}

#[test]
fn async_return_runs_active_finally_before_completing_future() {
    let module = lower_source(
        r#"
Future<int> answer() async {
    try {
        return 40;
    } final {
        return 42;
    }
}
int main() { return 0; }
"#,
    );
    let resume = module
        .functions
        .iter()
        .find(|function| function.name == "answer__resume")
        .unwrap();
    let completed_values: Vec<_> = resume
        .blocks
        .iter()
        .filter_map(|block| match block.terminator {
            Terminator::AsyncComplete {
                value: Some(value), ..
            } => Some(value),
            _ => None,
        })
        .collect();
    assert_eq!(completed_values.len(), 1);
    let value = completed_values[0];
    assert!(resume.blocks.iter().flat_map(|block| &block.instructions).any(
            |instruction| matches!(instruction, Instruction::ConstInt { result, value: 42 } if *result == value)
        ));
}

#[test]
fn lowers_async_failures_to_future_failure_and_await_exception_checks() {
    let module = lower_source(
        r#"
Future<int> failAsync() async { throw "boom"; }
Future<int> main() async {
    try {
        return await failAsync();
    } catch (error) {
        return 42;
    }
}
"#,
    );
    let fail_resume = module
        .functions
        .iter()
        .find(|function| function.name == "failAsync__resume")
        .unwrap();
    assert!(
        fail_resume
            .blocks
            .iter()
            .any(|block| matches!(block.terminator, Terminator::AsyncFail { .. }))
    );

    let main_resume = module
        .functions
        .iter()
        .find(|function| function.name == "main__resume")
        .unwrap();
    assert!(
        main_resume
            .blocks
            .iter()
            .flat_map(|block| &block.instructions)
            .any(|instruction| matches!(instruction, Instruction::ExceptionHas { .. }))
    );
    assert!(
        main_resume
            .blocks
            .iter()
            .flat_map(|block| &block.instructions)
            .any(|instruction| matches!(instruction, Instruction::ExceptionTake { .. }))
    );
}

#[test]
fn lowers_async_generator_and_await_for_state_machines() {
    let module = lower_source(
        r#"
Future<int> twenty() async { return 20; }
Stream<int> values() async* {
    int value = await twenty();
    yield value;
    yield 22;
}
Future<int> main() async {
    int sum = 0;
    await for (int value in values()) { sum += value; }
    return sum;
}
"#,
    );
    let stream_constructor = module
        .functions
        .iter()
        .find(|f| f.name == "values")
        .unwrap();
    let stream_resume = module
        .functions
        .iter()
        .find(|f| f.name == "values__stream_resume")
        .unwrap();
    let stream_close = module
        .functions
        .iter()
        .find(|f| f.name == "values__stream_close")
        .unwrap();
    assert!(
        stream_constructor
            .blocks
            .iter()
            .flat_map(|b| &b.instructions)
            .any(|instruction| matches!(instruction, Instruction::StreamNew { .. }))
    );
    assert!(
        stream_resume
            .blocks
            .iter()
            .any(|block| matches!(block.terminator, Terminator::StreamSuspend { .. }))
    );
    assert!(
        stream_resume
            .blocks
            .iter()
            .any(|block| matches!(block.terminator, Terminator::StreamYield { .. }))
    );
    assert!(
        stream_close.async_resume && stream_close.generator_resume && stream_close.generator_close
    );

    let main_resume = module
        .functions
        .iter()
        .find(|f| f.name == "main__resume")
        .unwrap();
    assert!(
        main_resume
            .blocks
            .iter()
            .flat_map(|b| &b.instructions)
            .any(|instruction| matches!(instruction, Instruction::StreamRequestNext { .. }))
    );
    assert!(
        main_resume
            .blocks
            .iter()
            .flat_map(|b| &b.instructions)
            .any(|instruction| matches!(instruction, Instruction::StreamCurrent { .. }))
    );
}

#[test]
fn lowers_async_await_to_future_state_machine() {
    let module = lower_source(
        r#"
Future<int> answer() async { return 42; }
Future<int> main() async { int value = await answer(); return value; }
"#,
    );
    let constructor = module.functions.iter().find(|f| f.name == "main").unwrap();
    let resume = module
        .functions
        .iter()
        .find(|f| f.name == "main__resume")
        .unwrap();
    assert!(!constructor.async_resume);
    assert!(resume.async_resume);
    assert!(
        constructor
            .blocks
            .iter()
            .flat_map(|b| &b.instructions)
            .any(|i| matches!(i, Instruction::AsyncFutureNew { .. }))
    );
    assert!(
        resume
            .blocks
            .iter()
            .any(|b| matches!(b.terminator, Terminator::AsyncSuspend { .. }))
    );
    assert!(
        resume
            .blocks
            .iter()
            .any(|b| matches!(b.terminator, Terminator::AsyncComplete { .. }))
    );
}
