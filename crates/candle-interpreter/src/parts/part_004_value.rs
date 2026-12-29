#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    NativeZlib(Rc<candle_zlib::Stream>),
    NativeWasm(Rc<candle_wasm::Resource>),
    NativeBytes(Rc<candle_typed_data::Buffer>),
    Int(i64),
    Double(f64),
    Bool(bool),
    Char(char),
    String(String),
    Object(usize),
    Type(String),
    /// `Rc<RefCell<..>>` so containers are **reference values** like in the
    /// native backend: `row.add(x)` or `m[k] = v` through an alias must be
    /// visible through every other alias (and through the slot it came from).
    /// A plain `Vec<Value>` made `List`/`Map`/`Set` value types in the
    /// interpreter only — `Map b = slots[i]; b[k] = v;` mutated a copy.
    List(Rc<RefCell<Vec<Value>>>),
    Iterator(Rc<RefCell<IteratorState>>),
    Generator(Rc<RefCell<GeneratorState>>),
    Future(FutureHandle),
    Duration(i64),
    HttpResponse {
        status_code: i64,
        headers: Vec<(String, String)>,
        body: String,
    },
    Set(Rc<RefCell<Vec<Value>>>),
    /// Panum numeric array: flat `f64` storage plus shape (row-major).
    ///
    /// Aliases share the mutable handle. A reshape gets its own handle to
    /// the same storage and detaches lazily on the first write.
    Array {
        data: Rc<RefCell<Rc<Vec<f64>>>>,
        shape: Rc<[i64]>,
    },
    Map(Rc<RefCell<Vec<(Value, Value)>>>),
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

/// Match the native iterator model: passing a cursor copies the handle, not
/// the sequence or the cursor position. The collection is live, while a
/// string iterator owns one immutable string and advances by UTF-8 byte offset.
#[derive(Debug, PartialEq)]
pub enum IteratorState {
    Collection {
        values: Rc<RefCell<Vec<Value>>>,
        index: i64,
    },
    Text {
        text: String,
        next: usize,
        current: Option<char>,
    },
}

impl IteratorState {
    fn move_next(&mut self) -> bool {
        match self {
            Self::Collection { values, index } => {
                let len = values.borrow().len() as i64;
                *index = (*index + 1).min(len);
                *index < len
            }
            Self::Text { text, next, current } => {
                *current = text[*next..].chars().next();
                if let Some(c) = *current {
                    *next += c.len_utf8();
                    true
                } else {
                    false
                }
            }
        }
    }

    fn current(&self) -> Option<Value> {
        match self {
            Self::Collection { values, index } => values.borrow().get(*index as usize).cloned(),
            Self::Text { current, .. } => current.map(Value::Char),
        }
    }
}

impl Value {
    /// Shared `List` container (see the `List` variant comment).
    pub fn list(values: Vec<Value>) -> Self {
        Self::List(Rc::new(RefCell::new(values)))
    }

    /// Shared `Set` container.
    pub fn set(values: Vec<Value>) -> Self {
        Self::Set(Rc::new(RefCell::new(values)))
    }

    /// Shared `Map` container.
    pub fn map(entries: Vec<(Value, Value)>) -> Self {
        Self::Map(Rc::new(RefCell::new(entries)))
    }
}

#[derive(Debug)]
pub struct FileState {
    path: String,
    mode: i64,
    content_type: i64,
    encoding: i64,
    handle: Option<OsFile>,
}

