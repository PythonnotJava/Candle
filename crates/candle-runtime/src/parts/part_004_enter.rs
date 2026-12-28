impl ParallelRegionGuard {
    fn enter() -> Self {
        let mut running = RUNNING_WORKERS.lock().unwrap();
        ACTIVE_PARALLEL_REGIONS.fetch_add(1, Ordering::SeqCst);
        let nested = IN_WORKER.get();
        if nested {
            // The parent has published its roots and is about to wait for its children.
            *running -= 1;
        }
        let initial_allocations = heap().lock().unwrap().allocations;
        Self {
            nested,
            initial_allocations,
        }
    }
}
