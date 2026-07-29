/// Called by each worker at an iteration boundary (or before exiting its work
/// loop). If a safepoint is requested, the worker enters the barrier and
/// either performs collection (if it is the last to arrive) or spins until
/// collection completes.
///
/// `worker_count` is the fixed number of spawned workers for this parallel
/// invocation (never changes).
#[inline]
fn safepoint_barrier_poll(barrier: &SafepointBarrier, worker_count: usize) {
    if !GC_SAFEPOINT_REQUESTED.load(Ordering::Acquire) {
        return;
    }
    safepoint_barrier_enter(barrier, worker_count);
}

/// Slow path: enter barrier and either collect or wait.
#[cold]
fn safepoint_barrier_enter(barrier: &SafepointBarrier, worker_count: usize) {
    let my_epoch = barrier.epoch.load(Ordering::Acquire);
    let arrived = barrier.arrived.fetch_add(1, Ordering::AcqRel) + 1;

    if arrived == worker_count {
        // Last to arrive — all workers are at safe points. Collect.
        unsafe {
            heap().lock().expect("Candle heap lock poisoned").collect();
        }
        // Reset: clear arrived, advance epoch, clear request.
        barrier.arrived.store(0, Ordering::Release);
        GC_SAFEPOINT_REQUESTED.store(false, Ordering::Release);
        barrier.epoch.fetch_add(1, Ordering::Release);
    } else {
        // Not last — spin until the epoch advances (collector has finished).
        while barrier.epoch.load(Ordering::Acquire) == my_epoch {
            std::hint::spin_loop();
        }
    }
}

struct Heap {
    objects: Vec<usize>,
    object_set: std::collections::HashSet<usize>,
    roots: Vec<usize>,
    allocations: u64,
    collections: u64,
    next_collection: usize,
    stress: bool,
}

