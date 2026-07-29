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

/// Executes a Candle compilation unit on a worker with an explicit stack.
///
/// The tree-walking interpreter intentionally mirrors nested Candle calls with
/// Rust calls. Windows executables commonly provide only a 1 MiB main-thread
/// stack, which is too small for large bootstrapping programs even when their
/// runtime call depth is valid. The CLI uses this entry point and already
/// represents uncaught runtime failures as display strings.
pub fn execute_with_stack(unit: &CompilationUnit) -> Result<ExecutionResult, String> {
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .name("candle-interpreter".into())
            .stack_size(INTERPRETER_STACK_SIZE)
            .spawn_scoped(scope, || {
                Interpreter::new(unit)
                    .run()
                    .map_err(|error| error.to_string())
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
}

#[derive(Debug, Clone, PartialEq)]
pub struct GeneratorState {
    function: FunctionDeclaration,
    scopes: Vec<HashMap<String, Slot>>,
    frames: Vec<GeneratorFrame>,
    current: Option<Value>,
    completed: bool,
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

struct Interpreter<'a> {
    functions: HashMap<&'a str, &'a FunctionDeclaration>,
    classes: HashMap<&'a str, &'a ClassDeclaration>,
    extensions: Vec<&'a ExtensionDeclaration>,
    objects: Vec<ObjectInstance>,
    scopes: Vec<HashMap<String, Slot>>,
    output: String,
    closure_captures: Vec<Vec<Value>>,
    closure_self: Vec<Option<Value>>,
    static_fields: HashMap<String, Slot>,
    current_class: Vec<Option<String>>,
}

