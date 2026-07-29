fn error(message: impl Into<String>) -> LowerError {
    LowerError {
        message: message.into(),
    }
}
