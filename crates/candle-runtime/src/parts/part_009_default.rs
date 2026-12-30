impl Default for Heap {
    fn default() -> Self {
        let stress =
            std::env::var("CANDLE_GC_STRESS").is_ok_and(|value| value != "0" && !value.is_empty());
        let next_collection = std::env::var("CANDLE_GC_THRESHOLD")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(100_000usize);
        Self {
            objects: Vec::new(),
            object_set: std::collections::HashSet::new(),
            roots: Vec::new(),
            worker_roots: Vec::new(),
            parallel_errors: Vec::new(),
            #[cfg(feature = "devtools")]
            profile_peak: 0,
            allocations: 0,
            collections: 0,
            next_collection: next_collection.max(1),
            array_bytes_since_gc: 0,
            stress,
        }
    }
}

// Raw addresses are only dereferenced while holding the heap mutex. The ABI
// accepts roots from generated native stack slots, so addresses cannot be
// represented as Rust references with static lifetimes.
