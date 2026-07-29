

impl ParallelRegionGuard {
    fn enter() -> Self {
        ACTIVE_PARALLEL_REGIONS.fetch_add(1, Ordering::SeqCst);
        Self
    }
}

