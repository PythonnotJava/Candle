impl fmt::Display for Value {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Int(value) => write!(formatter, "{value}"),
            Self::Double(value) => write!(formatter, "{value}"),
            Self::Bool(value) => write!(formatter, "{value}"),
            Self::Char(value) => write!(formatter, "{value}"),
            Self::String(value) => write!(formatter, "{value}"),
            Self::Object(id) => write!(formatter, "<object#{id}>"),
            Self::Type(name) => write!(formatter, "{name}"),
            Self::List(values) => write!(formatter, "{:?}", values.borrow()),
            Self::Iterator(_) => write!(formatter, "<iterator>"),
            Self::Generator(_) => write!(formatter, "<generator>"),
            Self::Future(_) => write!(formatter, "<future>"),
            Self::Duration(microseconds) => write!(formatter, "Duration({microseconds}us)"),
            Self::NativeZlib(_) => formatter.write_str("<zlib>"),
            Self::NativeWasm(_) => formatter.write_str("<wasm>"),
            Self::NativeBytes(b) => write!(formatter, "<buffer {}>", b.size()),
            Self::AtomicInt(value) => {
                write!(formatter, "AtomicInt({})", value.0.load(std::sync::atomic::Ordering::SeqCst))
            }
            Self::HttpResponse { status_code, .. } => {
                write!(formatter, "HttpResponse({status_code})")
            }
            Self::Set(values) => write!(formatter, "{:?}", values.borrow()),
            Self::Array { shape, .. } => write!(formatter, "Array(shape={shape:?})"),
            Self::Map(values) => write!(formatter, "{:?}", values.borrow()),
            Self::Function(name) => write!(formatter, "<function {name}>"),
            Self::Closure { function, .. } => write!(formatter, "<closure {function}>"),
            Self::Cell(_) => write!(formatter, "<cell>"),
            Self::TypedException { message, .. } => write!(formatter, "{message}"),
            Self::File(state) => write!(formatter, "File({})", state.borrow().path),
            Self::IoOption { class, id } => write!(formatter, "{class}({id})"),
            Self::Stdout => write!(formatter, "stdout"),
            Self::Stderr => write!(formatter, "stderr"),
            Self::Stdin => write!(formatter, "stdin"),
            Self::Null => write!(formatter, "null"),
            Self::Void => Ok(()),
        }
    }
}

