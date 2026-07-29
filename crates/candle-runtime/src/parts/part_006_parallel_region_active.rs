fn parallel_region_active() -> bool {
    ACTIVE_PARALLEL_REGIONS.load(Ordering::SeqCst) != 0
}

// --- Parallel GC Safepoint Protocol ---
//
// When the heap threshold is exceeded during a parallel region, the allocating
// thread sets GC_SAFEPOINT_REQUESTED. Workers cooperatively park at iteration
// boundaries using a stack-local barrier passed into each worker closure.
// The last worker to park performs the collection and signals completion.
//
// Key invariant: `worker_count` in the barrier is the number of spawned
// workers and never changes. Every worker MUST call `safepoint_barrier_poll`
// before exiting its work loop to ensure the barrier can always reach
// consensus (even for workers that have no more work to do).

/// True when a GC collection has been requested and workers should park.
static GC_SAFEPOINT_REQUESTED: AtomicBool = AtomicBool::new(false);

/// Stack-local barrier state shared (by reference) among workers within a
/// single parallel invocation.
struct SafepointBarrier {
    /// How many workers have arrived at the barrier in the current epoch.
    arrived: AtomicUsize,
    /// Monotonically increasing epoch counter. Workers spin until epoch
    /// advances past the value they observed when entering the barrier.
    epoch: AtomicUsize,
}

