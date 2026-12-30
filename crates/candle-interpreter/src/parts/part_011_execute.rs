#[derive(Debug, Clone, PartialEq)]
pub struct ExecutionResult {
    pub exit_code: i64,
    pub output: String,
}

const INTERPRETER_STACK_SIZE: usize = 16 * 1024 * 1024;

/// Executes a Candle compilation unit on the current thread.
pub fn execute(unit: &CompilationUnit) -> Result<ExecutionResult, RuntimeError> {
    Interpreter::new(unit).run()
}

/// Like execute(), but argv() uses the supplied per-run arguments including
/// the program name. The host process and other interpreters remain untouched.
pub fn execute_with_args(
    unit: &CompilationUnit,
    argv: &[String],
) -> Result<ExecutionResult, RuntimeError> {
    let mut interpreter = Interpreter::new(unit);
    interpreter.argv = Some(argv);
    interpreter.run()
}

/// Executes a Candle compilation unit on a worker with an explicit stack.
///
/// The tree-walking interpreter intentionally mirrors nested Candle calls with
/// Rust calls. Windows executables commonly provide only a 1 MiB main-thread
/// stack, which is too small for large bootstrapping programs even when their
/// runtime call depth is valid. This entry point captures standard output.
pub fn execute_with_stack(unit: &CompilationUnit) -> Result<ExecutionResult, String> {
    run_on_stack(unit, None, &Default::default())
}

/// Run an interactive CLI program with its own argv and live standard streams.
/// The captured-output entry points above remain available for embedders.
pub fn execute_program(unit: &CompilationUnit, argv: &[String]) -> Result<i64, String> {
    execute_program_with_plugins(unit, argv, &Default::default())
}

/// Only declared native symbols from the selected packages may load a plug-in.
pub fn execute_program_with_plugins(unit: &CompilationUnit, argv: &[String], plugins: &std::collections::BTreeMap<String, std::path::PathBuf>) -> Result<i64,String> {
    run_on_stack(unit, Some(argv), plugins).map(|result| result.exit_code)
}

fn run_on_stack(
    unit: &CompilationUnit,
    program: Option<&[String]>,
    plugins: &std::collections::BTreeMap<String, std::path::PathBuf>,
) -> Result<ExecutionResult, String> {
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .name("candle-interpreter".into())
            .stack_size(INTERPRETER_STACK_SIZE)
            .spawn_scoped(scope, || {
                let _scope = extension::install(plugins);
                let mut interpreter = Interpreter::new(unit);
                interpreter.argv = program;
                interpreter.live_stdout = program.is_some();
                interpreter.run().map_err(|error| error.to_string())
            })
            .map_err(|error| format!("failed to start interpreter: {error}"))?
            .join()
            .map_err(|_| "interpreter worker panicked".to_owned())?
    })
}

#[derive(Debug, Clone, PartialEq)]
struct Slot {
    value: Value,
    mutable: bool,
    operand_type: OperandType,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GeneratorState {
    function: FunctionDeclaration,
    scopes: Vec<HashMap<String, Slot>>,
    frames: Vec<GeneratorFrame>,
    current: Option<Value>,
    completed: bool,
    pending_next: bool,
    failure: Option<RuntimeError>,
    class: Option<String>,
    captures: Vec<Value>,
    closure_self: Option<Value>,
}

#[derive(Debug, Clone, PartialEq)]
enum GeneratorFrame {
    Block {
        block: Block,
        index: usize,
        owns_scope: bool,
    },
    When {
        statement: WhenStatement,
        phase: LoopPhase,
    },
    For {
        statement: ForStatement,
        phase: ForPhase,
    },
    ForEach {
        statement: ForEachStatement,
        source: Value,
        index: usize,
    },
    Try {
        catches: Vec<CatchClause>,
        finalizer: Option<Block>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LoopPhase {
    Condition,
    Body,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ForPhase {
    Initialize,
    Condition,
    Body,
    Increment,
}

#[derive(Debug, Clone)]
struct ObjectInstance {
    class: String,
    fields: HashMap<String, Value>,
}

enum Flow {
    Continue,
    LoopContinue,
    Break,
    Return(Value),
}

struct Interpreter<'a, 'task> {
    argv: Option<&'a [String]>,
    live_stdout: bool,
    decls: Rc<Declarations<'a>>,
    world: World<'a>,
    yielder: Option<&'task scheduler::Suspension<'a>>,
    scopes: Vec<HashMap<String, Slot>>,
    closure_captures: Vec<Vec<Value>>,
    closure_self: Vec<Option<Value>>,
    current_class: Vec<Option<String>>,
}

// Index the compilation unit once, even when many async calls are pending.
struct Declarations<'a> {
    functions: HashMap<&'a str, &'a FunctionDeclaration>,
    classes: HashMap<&'a str, &'a ClassDeclaration>,
    extensions: Vec<&'a ExtensionDeclaration>,
    /// CIR 的 class id 分配：内置表 + unit 里声明的顺序号（从 100 起）。
    /// 解释器曾经用「按名字排序后的下标 + 100」，与原生后端的 id 对不上（`typeOf(x).id`
    /// 差 1），e2e 的 prelude_type 因此挂掉。这里改成同一套编号。
    class_ids: HashMap<&'a str, u32>,
    // Reverse of class_ids for user classes (ids 100 and up).
    class_names: Vec<&'a str>,
    /// `ellipsis T f(...);` 声明但没有函数体的外部函数名（原生库 FFI）。
    /// 解释器没有它们的实现（窗口、绘制、输入全在原生侧），调用时按返回类型给零值。
    external_functions: HashMap<&'a str, ()>,
    /// 外部函数名 -> 返回类型名（用于决定零值）。
    external_signatures: HashMap<&'a str, &'a str>,
}

