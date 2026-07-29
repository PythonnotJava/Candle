

impl Clone for AtomicIntValue {
    fn clone(&self) -> Self {
        Self(std::sync::atomic::AtomicI64::new(
            self.0.load(std::sync::atomic::Ordering::SeqCst),
        ))
    }
}

