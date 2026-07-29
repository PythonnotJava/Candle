impl Drop for ParallelRegionGuard {
    fn drop(&mut self) {
        if ACTIVE_PARALLEL_REGIONS.fetch_sub(1, Ordering::SeqCst) == 1 {
            // The last worker team has joined. Clear any residual safepoint
            // request (e.g. set on the final iteration but barrier completed
            // before the check) and perform a final collection.
            GC_SAFEPOINT_REQUESTED.store(false, Ordering::Relaxed);
            let _ = candle_rt_gc_collect();
        }
    }
}

