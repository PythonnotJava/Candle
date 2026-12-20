#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Int(i64),
    Double(f64),
    Bool(bool),
    Char(char),
    String(String),
    Object(usize),
    Type(String),
    List(Vec<Value>),
    Iterator {
        values: Vec<Value>,
        index: i64,
    },
    Generator(Rc<RefCell<GeneratorState>>),
    Future(Rc<Result<Value, RuntimeError>>),
    Duration(i64),
    HttpResponse {
        status_code: i64,
        headers: Vec<(String, String)>,
        body: String,
    },
    Set(Vec<Value>),
    /// Panum numeric array: flat `f64` storage plus shape (row-major).
    ///
    /// The buffer is shared (`Rc<RefCell<..>>`) because the runtime mutates the
    /// array object in place: `a._set_flat(i, v)` has to be visible through
    /// every alias of `a`, exactly like the native backend's shared payload.
    Array {
        data: Rc<std::cell::RefCell<Vec<f64>>>,
        shape: Vec<i64>,
    },
    Map(Vec<(Value, Value)>),
    Function(String),
    Closure {
        function: String,
        captures: Vec<Value>,
    },
    Cell(Rc<RefCell<Value>>),
    AtomicInt(Rc<AtomicIntValue>),
    TypedException {
        class: String,
        message: String,
    },
    File(Rc<RefCell<FileState>>),
    IoOption {
        class: String,
        id: i64,
    },
    Stdout,
    Stderr,
    Stdin,
    Null,
    Void,
}

#[derive(Debug)]
pub struct FileState {
    path: String,
    mode: i64,
    content_type: i64,
    encoding: i64,
    handle: Option<OsFile>,
}

