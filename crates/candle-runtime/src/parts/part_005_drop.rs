impl Drop for ParallelRegionGuard {
    fn drop(&mut self) {
        let mut running = RUNNING_WORKERS.lock().unwrap();
        if self.nested {
            *running += 1;
        }
        let mut heap = heap().lock().unwrap();
        if ACTIVE_PARALLEL_REGIONS.fetch_sub(1, Ordering::SeqCst) == 1 {
            // An allocation-free region has no worker garbage to reclaim.
            let requested = GC_SAFEPOINT_REQUESTED.swap(false, Ordering::AcqRel);
            if requested || heap.allocations != self.initial_allocations {
                unsafe { heap.collect() };
            }
        }
    }
}
