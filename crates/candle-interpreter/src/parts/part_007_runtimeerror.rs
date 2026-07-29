#[derive(Debug, Clone, PartialEq)]
pub struct RuntimeError {
    pub message: String,
    pub value: Option<Value>,
}

