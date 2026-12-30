use super::lower::generator_reference_mask;
use super::*;
use candle_bind::bind_calls;
use candle_generics::monomorphize;
use candle_lambda::lift_lambdas;
use candle_lexer::lex;
use candle_parser::parse;
use candle_semantic::check;
use candle_source::FileId;

mod prune;

fn lower_source_result(source: &str) -> Result<Module, LowerError> {
    let lexed = lex(FileId(0), source);
    let parsed = parse(source, &lexed.tokens);
    let unit = parsed.unit.unwrap();
    // Mirror candlec: callbacks receive their concrete Function types after
    // specialization and lambda lifting, before semantic checking.
    let unit = monomorphize(&unit).unwrap();
    let unit = lift_lambdas(&unit).unwrap();
    let unit = monomorphize(&unit).unwrap();
    let unit = bind_calls(&unit).unwrap();
    let diagnostics = check(&unit).diagnostics;
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    lower(&unit)
}

fn lower_source(source: &str) -> Module {
    lower_source_result(source).unwrap()
}

#[test]
fn stdin_read_line_is_a_nullable_string_call_with_exception_propagation() {
    let module = lower_source(r#"
int main() {
    String? first = stdin.readLine();
    print(first ?? "EOF");
    print(stdin.readLine() ?? "EOF");
    return 0;
}
"#);
    let main = module.functions.iter().find(|f| f.name == "main").unwrap();
    let mut reads = 0;
    for block in &main.blocks {
        for (i, op) in block.instructions.iter().enumerate() {
            if let Instruction::StdCall { result: Some(id), symbol, arguments, .. } = op {
                if symbol == "candle_rt_stdin_read_line" {
                    reads += 1;
                    assert!(arguments.is_empty());
                    assert_eq!(main.value_types[*id as usize], CirType::String);
                    assert!(matches!(block.instructions.get(i + 1), Some(Instruction::ExceptionHas { .. })));
                }
            }
        }
    }
    assert_eq!(reads, 2);
}

#[test]
fn synthetic_exception_subclasses_share_the_runtime_message_slot() {
    let module = lower_source(r#"
String readRange(RangeError e) { return e.message; }
String readError(Error e) { return e.message; }
String readException(Exception e) { return e.message; }
int main() {
    RangeError error = RangeError("range");
    print(readRange(error));
    print(readError(error));
    print(readException(error));
    return 0;
}
"#);
    for name in ["readRange", "readError", "readException"] {
        let f = module.functions.iter().find(|f| f.name == name).unwrap();
        assert!(f.blocks.iter().flat_map(|b| &b.instructions)
            .any(|op| matches!(op, Instruction::FieldGet { index: 0, .. })), "{name}");
    }
    let main = module.functions.iter().find(|f| f.name == "main").unwrap();
    let ops = || main.blocks.iter().flat_map(|b| &b.instructions);
    assert!(ops().any(|op| matches!(op, Instruction::ObjectNew {
        field_count: 1, reference_mask: 1, ..
    })));
    assert_eq!(ops().filter(|op| matches!(op, Instruction::FieldSet { .. })).count(), 1);
}

#[test]
fn nested_index_failures_leave_lifted_lambdas_before_the_outer_lookup() {
    let module = lower_source(r#"
String Function(int) makeLookup() {
    Map<String, String> map = Map<String, String>();
    List<String> list = ["key"];
    return lambda (int i) => "" + map[list[i]];
}
int main() {
    String Function(int) lookup = makeLookup();
    try { print(lookup(2)); }
    catch (RangeError error) { return 0; }
    catch (KeyError error) { return 1; }
    return 2;
}
"#);
    let lambda = module.functions.iter()
        .find(|f| f.name.starts_with("__candle_lambda_")).unwrap();
    let first = lambda.blocks.iter().find(|b| {
        b.instructions.iter().any(|op| matches!(op, Instruction::ListGet { .. }))
    }).unwrap();
    assert!(matches!(first.instructions.last_chunk::<2>(), Some([
        Instruction::ListGet { .. }, Instruction::ExceptionHas { .. }
    ])));
    let Terminator::Branch { then_block, else_block, .. } = first.terminator else {
        panic!("the list read must guard the map read")
    };
    assert!(matches!(lambda.blocks[then_block as usize].terminator, Terminator::ExceptionReturn));
    let second = &lambda.blocks[else_block as usize];
    assert!(matches!(second.instructions.last_chunk::<2>(), Some([
        Instruction::MapGet { .. }, Instruction::ExceptionHas { .. }
    ])));
    let Terminator::Branch { then_block, .. } = second.terminator else {
        panic!("the map read must guard the concatenation")
    };
    assert!(matches!(lambda.blocks[then_block as usize].terminator, Terminator::ExceptionReturn));
}

#[test]
fn string_range_failures_are_propagated_before_using_the_result() {
    let module = lower_source(r#"
char stringIndex(String s, int i) { return s[i]; }
char stringPoint(String s, int i) { return s.codePointAt(i); }
String stringPart(String s, int i) { return s.substring(0, i); }
int main() { return 0; }
"#);
    for name in ["stringIndex", "stringPoint", "stringPart"] {
        let f = module.functions.iter().find(|f| f.name == name).unwrap();
        let first = &f.blocks[0];
        assert!(matches!(first.instructions.last_chunk::<2>(), Some([
            Instruction::StringCodePointAt { .. } | Instruction::StringSubstring { .. },
            Instruction::ExceptionHas { .. }
        ])), "{name}");
        let Terminator::Branch { then_block, .. } = first.terminator else { panic!("{name}") };
        assert!(matches!(f.blocks[then_block as usize].terminator, Terminator::ExceptionReturn));
    }
}

#[test]
fn method_exceptions_escape_before_the_next_argument_or_store() {
    let module = lower_source(r#"
class Demo {
    int n = 0;
    int fail() { throw "boom"; }
    void bail() { throw "boom"; }
    int later() { this.n = 1; return 0; }
    int sum(int a, int b) { return a + b; }
    int nested() { return this.sum(this.fail(), this.later()); }
    void stop() { this.bail(); this.n = 1; }
    void cleanup() {
        try { this.bail(); }
        final { this.later(); this.n = 2; }
    }
}
int main() { return 0; }
"#);
    for name in ["Demo__nested", "Demo__stop", "Demo__cleanup"] {
        let f = module.functions.iter().find(|f| f.name == name).unwrap();
        let entry = &f.blocks[0];
        assert!(matches!(entry.instructions.last_chunk::<2>(), Some([
            Instruction::VirtualCall { .. }, Instruction::ExceptionHas { .. }
        ])), "{name}");
        let Terminator::Branch { then_block, .. } = entry.terminator else { panic!("{name}") };
        let failure = &f.blocks[then_block as usize];
        if name == "Demo__cleanup" {
            assert!(matches!(failure.instructions.first(), Some(Instruction::ExceptionTake { .. })));
        } else {
            assert!(matches!(failure.terminator, Terminator::ExceptionReturn));
        }
    }
    let nested = module.functions.iter().find(|f| f.name == "Demo__nested").unwrap();
    assert!(nested.blocks.iter().any(|b| matches!(b.instructions.last_chunk::<2>(), Some([
        Instruction::VirtualCall { .. }, Instruction::ConstBool { value: false, .. }
    ]))));
}

#[test]
fn parallel_primitives_keep_callbacks_and_check_each_call_before_using_its_result() {
    let module = lower_source(
        r#"
final class Array<T> {
    @builtin T _get_flat(int index) { unimplemented(); }
}
int plus(int a, int b) { return a + b; }
double compute(Array<double> a, double scale) {
    int end = stdParallelMaxWorkers();
    stdParallelForRange(0, end, 1, lambda (int i) { print(i); });
    stdParallelForChunks(0, end, 2, lambda (int start, int stop) { print(stop - start); });
    int total = stdParallelReduceInt(0, end, 1, lambda (int i) => i, plus, 0);
    return stdParallelReduceDouble(0, end, 1,
        lambda (int i) => i * scale + a._get_flat(i),
        lambda (double x, double y) => x + y, 0.0);
}
int main() { return 0; }
"#,
    );
    let compute = module.functions.iter().find(|f| f.name == "compute").unwrap();
    let mut calls = Vec::new();
    for block in &compute.blocks {
        for (i, op) in block.instructions.iter().enumerate() {
            let Instruction::StdCall { symbol, arguments, .. } = op else { continue };
            assert!(matches!(block.instructions.get(i + 1), Some(Instruction::ExceptionHas { .. })));
            let types = arguments.iter().map(|id| compute.value_types[*id as usize]).collect::<Vec<_>>();
            calls.push((symbol.as_str(), types));
        }
    }
    use CirType::{Double, Function, Int};
    assert_eq!(calls, [
        ("candle_rt_parallel_max_workers", vec![]),
        ("candle_rt_parallel_for_range", vec![Int, Int, Int, Function]),
        ("candle_rt_parallel_for_chunks", vec![Int, Int, Int, Function]),
        ("candle_rt_parallel_reduce_int", vec![Int, Int, Int, Function, Function, Int]),
        ("candle_rt_parallel_reduce_double", vec![Int, Int, Int, Function, Function, Double]),
    ]);
}

#[test]
fn primitive_type_assertions_never_pass_scalars_to_unbox_helpers() {
    let module = lower_source(
        r#"
double identity(double x) { return x assert double; }
double checked(int x) { return x assert double; }
int main() { return 0; }
"#,
    );
    let identity = module.functions.iter().find(|f| f.name == "identity").unwrap();
    assert!(!identity.blocks.iter().flat_map(|b| &b.instructions).any(|op|
        matches!(op, Instruction::TypeAssert { .. } | Instruction::BoxValue { .. })
    ));
    let checked = module.functions.iter().find(|f| f.name == "checked").unwrap();
    assert!(checked.blocks.iter().any(|b| matches!(b.instructions.last_chunk::<3>(), Some([
        Instruction::BoxValue { result, source_type: CirType::Int, .. },
        Instruction::TypeAssert { operand, target_type: CirType::Double, .. },
        Instruction::ExceptionHas { .. },
    ]) if result == operand)));
}

#[test]
fn panum_array_calls_evaluate_receivers_once_and_check_exceptions() {
    let module = lower_source(
        r#"
final class Array<T> {
    @builtin Array<T> _raw_copy() { unimplemented(); }
    @builtin Array<T> _raw_fill(double value) { unimplemented(); }
    @builtin Array<T> _raw_iota(double start, double step) { unimplemented(); }
    @builtin Array<T> _raw_transpose() { unimplemented(); }
    @builtin T _raw_dot(Array<T> other) { unimplemented(); }
    @builtin T _raw_variance(double mean) { unimplemented(); }
    @builtin T _parallel_reduce(T Function(T, T) callback, T initial) { unimplemented(); }
    @builtin Array<T> _parallel_map(T Function(T) callback) { unimplemented(); }
    @builtin T _get_flat(int index) { unimplemented(); }
    @builtin void _set_flat(int index, T value) { unimplemented(); }
    Array<T> copy() { return this._raw_copy(); }
}
double compute(Array<double> a, double bias) {
    Array<double> b = a._raw_fill(2.0).copy()._raw_iota(1.0, 2.0)._raw_transpose();
    b._set_flat(0, a._get_flat(0));
    double avg = b._raw_dot(a);
    double initial = b._raw_variance(avg);
    return b._parallel_map(lambda (double x) {
        double mapped = x + bias;
        return mapped;
    })._parallel_reduce(lambda (double x, double y) {
        double combined = x + y;
        return combined;
    }, initial);
}
double reader(Array<double> a) {
    return stdParallelReduceDouble(0, 1, 1, lambda (int i) => a._get_flat(i),
        lambda (double x, double y) => x + y, 0.0);
}
int main() { return 0; }
"#,
    );
    let compute = module.functions.iter().find(|f| f.name == "compute").unwrap();
    let mut calls = Vec::new();
    for block in &compute.blocks {
        for (i, instruction) in block.instructions.iter().enumerate() {
            let op = match instruction {
                Instruction::ArrayFill { .. } => "fill",
                Instruction::VirtualCall { .. } => "copy",
                Instruction::ArrayIota { .. } => "iota",
                Instruction::ArrayTranspose { .. } => "transpose",
                Instruction::ArrayGetFlat { .. } => "get",
                Instruction::ArraySetFlat { .. } => "set",
                Instruction::ArrayDot { .. } => "dot",
                Instruction::ArraySquaredDeviations { .. } => "deviations",
                Instruction::ArrayParallelMap { .. } => "map",
                Instruction::ArrayParallelReduce { closure, initial, .. } => {
                    assert_eq!(compute.value_types[*closure as usize], CirType::Function);
                    assert_eq!(compute.value_types[*initial as usize], CirType::Double);
                    "reduce"
                }
                _ => continue,
            };
            calls.push(op);
            assert!(matches!(block.instructions.get(i + 1), Some(Instruction::ExceptionHas { .. })),
                "missing exception check after {op}");
        }
    }
    assert_eq!(calls, [
        "fill", "copy", "iota", "transpose", "get", "set", "dot", "deviations", "map", "reduce",
    ]);
    assert!(module.functions.iter().flat_map(|f| &f.blocks).any(|b|
        matches!(b.instructions.last_chunk::<2>(), Some([
            Instruction::ArrayCopy { .. }, Instruction::ExceptionHas { .. },
        ]))
    ));
}

#[test]
fn sections_may_read_outer_locals_through_a_closure_environment() {
    // `parallel { section }` bodies used to be capture-free: reading an outer
    // local failed with "native parallel task cannot capture outer local".
    // Each section is now a closure (hidden `__closure` parameter + captures),
    // so reading — but not writing — an enclosing local is allowed.
    let module = lower_source(
        r#"
int main() {
    int outer = 42;
    parallel { section { print(outer); } }
    return 0;
}
"#,
    );
    let main = module
        .functions
        .iter()
        .find(|function| function.name == "main")
        .unwrap();
    let instructions: Vec<&Instruction> = main
        .blocks
        .iter()
        .flat_map(|block| &block.instructions)
        .collect();
    let closure = instructions
        .iter()
        .find(|instruction| matches!(instruction, Instruction::ClosureNew { .. }))
        .expect("the section task needs a closure environment for `outer`");
    let Instruction::ClosureNew { function, captures, .. } = closure else {
        unreachable!()
    };
    assert_eq!(captures.len(), 1, "only `outer` is captured");
    assert!(function.starts_with("__parallel_task_"));
    let task = module
        .functions
        .iter()
        .find(|candidate| candidate.name == *function)
        .expect("the lifted task function is emitted");
    assert_eq!(
        task.parameters.first().map(|parameter| parameter.name.as_str()),
        Some("__closure"),
        "a closure task takes the environment as its first parameter"
    );
    let run = instructions
        .iter()
        .find_map(|instruction| match instruction {
            Instruction::ParallelRun { tasks, .. } => Some(tasks),
            _ => None,
        })
        .expect("parallel run instruction");
    assert_eq!(run.len(), 1);
    assert!(run[0].closure.is_some());
}

#[test]
fn sections_may_not_write_outer_locals() {
    // Writing an outer local from a section would be a data race (sections run
    // concurrently), so it is rejected with a message that names the fix.
    let error = lower_source_result(
        r#"
int main() {
    int total = 0;
    parallel { section { total = total + 1; } }
    return 0;
}
"#,
    )
    .unwrap_err();
    assert!(
        error.message.contains("cannot write outer local `total`"),
        "unexpected message: {}",
        error.message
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
            |instruction| matches!(instruction, Instruction::ParallelRun { tasks, .. } if tasks.len() == 2)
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
fn inherited_and_own_callback_fields_are_traced() {
    let module = lower_source(r#"
class Control {
    int id;
    void Function()? click;
}
class Editor inherit Control {
    void Function(String)? change;
    double width;
}
int main() {
    Editor editor = Editor();
    editor.change = lambda(String s) { print(s); };
    return 0;
}
"#);
    assert!(module.functions.iter().flat_map(|f| &f.blocks)
        .flat_map(|b| &b.instructions)
        .any(|op| matches!(op, Instruction::ObjectNew {
            field_count: 4, reference_mask: 0b0110, ..
        })));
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
fn async_generator_methods_keep_the_receiver_across_an_await() {
    let module = lower_source(r#"
Future<int> step() async { return 1; }
final class Demo {
    int offset = 6;
    Stream<int> chunks() async* {
        int delta = await step();
        yield this.offset + delta;
    }
}
Future<int> main() async {
    int sum = 0;
    await for (int n in Demo().chunks()) { sum += n; }
    return sum - 7;
}
"#);
    let method = module.functions.iter().find(|f| f.name == "Demo__chunks").unwrap();
    let resume = module.functions.iter().find(|f| f.name == "Demo__chunks__stream_resume").unwrap();
    assert!(resume.async_resume && resume.generator_resume);
    assert!(resume.blocks.iter().any(|b| matches!(b.terminator, Terminator::StreamSuspend { .. })));
    assert!(resume.blocks.iter().any(|b| matches!(b.terminator, Terminator::StreamYield { .. })));
    assert!(method.blocks.iter().flat_map(|b| &b.instructions).any(|op| {
        matches!(op, Instruction::StreamNew { reference_mask, .. } if reference_mask & 2 != 0)
    }));
}

#[test]
fn nullable_future_payloads_preserve_class_and_boxed_scalar_types() {
    let module = lower_source(r#"
class Buffer { int length = 3; }
class Buffer_ { int count = 2; }
Future<Buffer?> bytes(bool flag) async {
    if (!flag) { return null; }
    return Buffer();
}
Future<Buffer_> other() async { return Buffer_(); }
Future<int?> number(bool flag) async {
    if (flag) { return 7; }
    return null;
}
Future<int> main() async {
    Buffer? data = await bytes(true);
    Buffer_ buffer = await other();
    int? value = await number(true);
    return data!.length + buffer.count + value!;
}
"#);
    let class_id = |name: &str| module.types.iter().find(|t| t.name == name).unwrap().id;
    let main = module.functions.iter().find(|f| f.name == "main__resume").unwrap();
    let results: Vec<_> = main.blocks.iter().flat_map(|b| &b.instructions).filter_map(|op| {
        if let Instruction::AsyncAwaitedValue { result, .. } = op {
            Some(main.value_types[*result as usize])
        } else {
            None
        }
    }).collect();
    assert_eq!(results, [
        CirType::Object(class_id("Buffer")),
        CirType::Object(class_id("Buffer_")),
        CirType::Nullable(ScalarType::Int),
    ]);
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
fn async_and_generator_parameters_use_dense_constructor_ids_and_distinct_frame_slots() {
    let module = lower_source(r#"
Future<int> later(String prefix, int n) async {
    Future<int> timer = Future.delayed(Duration(milliseconds: 1));
    await timer;
    return n;
}
Stream<int> events(String prefix, int n) async* { yield n; }
Iterable<int> items(String prefix, int n) sync* { yield n; }
int main() { return 0; }
"#);
    for (name, expected) in [("later", [1, 2]), ("events", [1, 2]), ("items", [0, 1])] {
        let f = module.functions.iter().find(|f| f.name == name).unwrap();
        assert_eq!(f.parameters.len(), 2);
        for (index, param) in f.parameters.iter().enumerate() {
            assert_eq!(param.local as usize, index);
            assert_eq!(f.locals[index].id, param.local);
            assert_eq!(f.locals[index].ty, param.ty);
        }
        let mut slots = Vec::new();
        for instruction in &f.blocks[0].instructions {
            match instruction {
                Instruction::AsyncSetSlot { index, .. }
                | Instruction::StreamSetSlot { index, .. }
                | Instruction::GeneratorSetSlot { index, .. } => slots.push(*index),
                _ => {}
            }
        }
        assert_eq!(slots, expected, "incorrect parameter slots for {name}");
    }
}

#[test]
fn spills_expression_operands_across_await_in_functions_and_streams() {
    let module = lower_source(r#"
Future<int> next() async { return 22; }
int add(int lhs, int rhs) { return lhs + rhs; }
Stream<int> values() async* { yield add(20, await next()); }
Future<int> main() async { int n = 20; n += await next(); return n; }
"#);
    let mut checked = 0;
    for f in module.functions.iter().filter(|f| f.async_resume && !f.generator_close) {
        let Some(suspend) = f.blocks.iter().find(|b| matches!(b.terminator,
            Terminator::AsyncSuspend { .. } | Terminator::StreamSuspend { .. }
        )) else { continue };
        let spills: Vec<_> = f.locals.iter()
            .filter(|local| local.name.starts_with("__await_v")).collect();
        assert_eq!(spills.len(), 1, "unexpected spills in {}", f.name);
        let slot = spills[0].id;
        // The exception check on next() branches before the suspension.
        // Save the left operand in its defining block, then consume a fresh
        // SSA value after the scheduler re-enters the function.
        assert!(f.blocks[0].instructions.iter().any(|inst|
            matches!(inst, Instruction::Store { local, .. } if *local == slot)));
        let (block, reloaded) = f.blocks.iter().find_map(|block| {
            block.instructions.iter().find_map(|inst| match inst {
                Instruction::Load { local, result } if *local == slot => Some((block, *result)),
                _ => None,
            })
        }).unwrap();
        assert_ne!(block.id, suspend.id);
        assert!(block.instructions.iter().any(|inst| match inst {
            Instruction::Binary { left, .. } => *left == reloaded,
            Instruction::Call { function, arguments, .. } =>
                function == "add" && arguments.first() == Some(&reloaded),
            _ => false,
        }));
        checked += 1;
    }
    assert_eq!(checked, 2);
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

#[test]
fn failed_signal_never_publishes_and_the_join_checks_exceptions() {
    let module = lower_source(r#"
int main() {
    parallel {
        section { signal(ready) { throw "failed"; } }
        delay(ready) section { print("unreachable"); }
    }
    return 0;
}
"#);
    let main = module.functions.iter().find(|f| f.name == "main").unwrap();
    let mut runs = 0;
    for block in &main.blocks {
        for (i, instruction) in block.instructions.iter().enumerate() {
            if matches!(instruction, Instruction::ParallelRun { .. }) {
                runs += 1;
                assert!(matches!(block.instructions.get(i + 1), Some(Instruction::ExceptionHas { .. })));
            }
        }
    }
    assert_eq!(runs, 1);
    assert!(!module.functions.iter().flat_map(|f| &f.blocks)
        .flat_map(|b| &b.instructions)
        .any(|i| matches!(i, Instruction::ParallelSignal { .. })));
}

#[test]
fn signal_edges_share_one_team_and_publish_before_the_producer_tail() {
    let module = lower_source(r#"
int main() {
    parallel {
        section { signal(a) { print(1); } print(2); signal(b) {} }
        delay(a) section { print(3); }
        delay(a,b) section { print(4); }
        section {}
    }
    return 0;
}
"#);
    let main = module.functions.iter().find(|f| f.name == "main").unwrap();
    let runs: Vec<_> = main.blocks.iter().flat_map(|b| &b.instructions)
        .filter_map(|i| match i {
            Instruction::ParallelRun { tasks, dependencies, .. } => Some((tasks, dependencies)),
            _ => None,
        }).collect();
    assert_eq!(runs.len(), 1);
    let (tasks, edges) = runs[0];
    assert_eq!(tasks.len(), 4);
    assert_eq!(edges.as_slice(), &[(0,1), (0,2), (1,2)]);
    let producer = module.functions.iter().find(|f| f.name == tasks[0].function).unwrap();
    let events: Vec<_> = producer.blocks.iter().flat_map(|b| &b.instructions)
        .filter_map(|i| match i {
            Instruction::ParallelSignal {signal, ..} => Some(10 + i64::from(*signal)),
            Instruction::ConstInt {value, ..} => Some(*value),
            _ => None,
        }).collect();
    assert_eq!(events, vec![1, 10, 2, 11]);
}

#[test]
fn min_max_must_assign_the_compared_value() {
    let wrong = "int main() { int best = 0; parallel for (int i = 0; i < 8; i++) {
        if (i > best) { best = i * 2; }
    } return best; }";
    assert!(lower_source_result(wrong).is_err());
    let right = wrong.replace("i > best", "(i * 2) > best");
    let module = lower_source(&right);
    assert!(module.functions.iter().flat_map(|f| &f.blocks).flat_map(|b| &b.instructions)
        .any(|inst| matches!(inst, Instruction::ParallelForRun { reduction: Some(ParallelReductionOp::Max), .. })));
}

#[test]
fn indexed_operators_read_and_write_once_with_exception_checks() {
    let module = lower_source(r#"
class Number {
    int n;
    Number(this.n);
    @operator Number __add__(int v) => Number(this.n + v);
    @operator Number __iadd__(int v) {
        if (v < 0) { throw "negative operand"; }
        return Number(this.n + v + 1);
    }
    @operator Number __inc__() {
        if (this.n < 0) { throw "negative number"; }
        return Number(this.n + 1);
    }
}
class Box {
    Number item = Number(3);
    @operator Number __get__(int index) {
        if (index < 0) { throw "negative key"; }
        return this.item;
    }
    @operator void __set__(int index, Number value) {
        if (index < 0) { throw "negative key"; }
        this.item = value;
    }
}
Box receiver() => Box();
int key() => 2;
int rhs() => 1;
int main() {
    receiver()[key()] += rhs();
    Number old = receiver()[key()]++;
    return old.n;
}
"#);
    let main = module.functions.iter().find(|f| f.name == "main").unwrap();
    let mut calls = Vec::new();
    let mut old = None;
    let mut reads = Vec::new();
    for block in &main.blocks {
        for (i, inst) in block.instructions.iter().enumerate() {
            if let Instruction::Call { result, function, arguments } = inst {
                calls.push(function.as_str());
                if function.contains("____") {
                    assert!(matches!(block.instructions.get(i + 1), Some(Instruction::ExceptionHas { .. })));
                }
                if function == "Box____get__" {
                    reads.push(arguments.clone());
                    old = *result;
                }
                if function == "Box____set__" {
                    assert_eq!(&arguments[..2], reads.last().unwrap());
                }
            }
        }
    }
    assert_eq!(calls, [
        "receiver", "key", "Box____get__", "rhs", "Number____iadd__", "Box____set__",
        "receiver", "key", "Box____get__", "Number____inc__", "Box____set__",
    ]);
    assert!(main.blocks.iter().flat_map(|b| &b.instructions)
        .any(|i| matches!(i, Instruction::Store { value, .. } if Some(*value) == old)));
}

#[test]
fn reflected_operators_preserve_operand_order_and_symbolic_results() {
    let module = lower_source(r#"
class Expr {
    @operator int __rsub__(double x) => 2;
    @operator Expr __ge__(Object x) => this;
    @operator bool __eq__(Expr other) => true;
}
class Plain { bool __eq__(Plain other) => true; }
int first() => 1;
Expr second() => Expr();
int main() {
    int result = first() - second();
    Expr e = 2 <= second();
    if (e != second()) { return 1; }
    if (Plain() == Plain() || e == null) { return 2; }
    return result;
}
"#);
    let main = module.functions.iter().find(|f| f.name == "main").unwrap();
    let mut calls = Vec::new();
    let mut inverted = false;
    for inst in main.blocks.iter().flat_map(|b| &b.instructions) {
        if let Instruction::Call { result, function, arguments } = inst {
            calls.push(function.as_str());
            if function == "Expr____rsub__" {
                assert_eq!(main.value_types[arguments[1] as usize], CirType::Double);
            }
            if function == "Expr____ge__" {
                assert_eq!(main.value_types[arguments[1] as usize], CirType::Object(3));
                assert_eq!(main.value_types[result.unwrap() as usize], main.value_types[arguments[0] as usize]);
            }
        }
        inverted |= matches!(inst, Instruction::Unary { operator: UnaryOperator::Not, .. });
    }
    assert_eq!(&calls[..3], ["first", "second", "Expr____rsub__"]);
    assert!(calls.contains(&"Expr____ge__"));
    assert_eq!(calls.iter().filter(|&&c| c == "Expr____eq__").count(), 1);
    assert!(!calls.contains(&"Plain____eq__"));
    assert!(inverted);
}

#[test]
fn nullable_iterator_uses_managed_boxes_and_unboxes_only_after_null_assertion() {
    let module = lower_source(r#"
class Cursor {
    bool done = false;
    @operator bool? __next__() {
        if (this.done) { return null; }
        this.done = true;
        return false;
    }
}
int main() {
    bool? b = Cursor().__next__();
    if (b == null || b!) { return 1; }
    return 0;
}
"#);
    let next = module.functions.iter().find(|f| f.name == "Cursor____next__").unwrap();
    assert_eq!(next.return_type, CirType::Nullable(ScalarType::Bool));
    assert!(next.blocks.iter().flat_map(|b| &b.instructions).any(|i|
        matches!(i, Instruction::BoxValue { source_type: CirType::Bool, .. })));
    let main = module.functions.iter().find(|f| f.name == "main").unwrap();
    let mut asserted = None;
    let mut unboxed = false;
    for i in main.blocks.iter().flat_map(|b| &b.instructions) {
        match i {
            Instruction::NullAssert { result, .. } => asserted = Some(*result),
            Instruction::TypeAssert { operand, target_type: CirType::Bool, .. } => {
                assert_eq!(Some(*operand), asserted);
                unboxed = true;
            }
            _ => {}
        }
    }
    assert!(unboxed);
}

#[test]
fn nullable_equality_boxes_identity_results_and_limits_virtual_candidates() {
    let module = lower_source(r#"
class Base {
    @operator bool? __eq__(Base x) => false;
}
class First inherit Base {}
class Second inherit Base {
    @operator @override bool? __eq__(Base x) => true;
}
class Third inherit Second {}
class Unrelated {
    @operator bool? __eq__(Base x) => false;
}
bool? compare(Base a, Base b) { return a == b; }
int main() { return 0; }
"#);
    let compare = module.functions.iter().find(|f| f.name == "compare").unwrap();
    let mut targets = Vec::new();
    let mut boxed = false;
    for i in compare.blocks.iter().flat_map(|b| &b.instructions) {
        match i {
            Instruction::VirtualCall { candidates, .. } => {
                targets.extend(candidates.iter().map(|(_, name)| name.as_str()));
            }
            Instruction::BoxValue { result, source_type: CirType::Bool, .. } => {
                assert_eq!(compare.value_types[*result as usize], CirType::Nullable(ScalarType::Bool));
                boxed = true;
            }
            _ => {}
        }
    }
    // First inherits the base fallback. Second and Third both override it.
    assert_eq!(targets, ["Base____eq__", "Second____eq__", "Second____eq__"]);
    assert!(boxed);
}

#[test]
fn guarded_super_argument_keeps_its_declared_type_for_default_null() {
    lower_source(r#"
class Options {
    int size() => 8;
}
class Base {
    final int size;
    Base(this.size);
}
class Child inherit Base {
    Child({Options? config = null}) : super(config == null ? 1 : config!.size());
}
int main() {
    Child a = Child();
    Child b = Child(config: Options());
    return a.size + b.size;
}
"#);
}
