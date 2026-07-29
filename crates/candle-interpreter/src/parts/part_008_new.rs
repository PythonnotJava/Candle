impl RuntimeError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            value: None,
        }
    }
    fn typed(class: &str, message: impl Into<String>) -> Self {
        let message = message.into();
        Self {
            value: Some(Value::TypedException {
                class: class.into(),
                message: message.clone(),
            }),
            message,
        }
    }
}

