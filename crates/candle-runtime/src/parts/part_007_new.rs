impl SafepointBarrier {
    fn new() -> Self {
        Self {
            arrived: AtomicUsize::new(0),
            epoch: AtomicUsize::new(0),
        }
    }
}

