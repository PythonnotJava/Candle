// Workers retiring after a throw or with no work remaining also participate
// in the last-arrival check. No thread has to spin waiting for a straggler.
fn collect_if_parked(running: &std::sync::MutexGuard<'_, usize>) {
    if **running == 0 && GC_SAFEPOINT_REQUESTED.load(Ordering::Acquire) {
        let mut heap = heap().lock().unwrap();
        unsafe { heap.collect() };
        GC_SAFEPOINT_REQUESTED.store(false, Ordering::Release);
        WORKERS_RESUME.notify_all();
    }
}

#[inline]
fn safepoint_barrier_poll() {
    if GC_SAFEPOINT_REQUESTED.load(Ordering::Acquire) {
        safepoint_barrier_enter();
    }
}

#[cold]
fn safepoint_barrier_enter() {
    let mut running = RUNNING_WORKERS.lock().unwrap();
    *running -= 1;
    collect_if_parked(&running);
    while GC_SAFEPOINT_REQUESTED.load(Ordering::Acquire) {
        running = WORKERS_RESUME.wait(running).unwrap();
    }
    *running += 1;
}

// A task waiting for network data must not prevent its peer from collecting
// and resuming. The operation may use only owned native data. Convert the
// arguments before entering it and allocate managed results after returning.
fn blocking_io<T>(operation: impl FnOnce() -> T) -> T {
    if !IN_WORKER.get() {
        return operation();
    }
    struct Resume;
    impl Drop for Resume {
        fn drop(&mut self) {
            *RUNNING_WORKERS.lock().unwrap() += 1;
        }
    }
    {
        let mut running = RUNNING_WORKERS.lock().unwrap();
        *running -= 1;
        collect_if_parked(&running);
    }
    let _resume = Resume;
    operation()
}

struct Heap {
    objects: Vec<usize>,
    object_set: std::collections::HashSet<usize>,
    roots: Vec<usize>,
    worker_roots: Vec<WorkerRoots>,
    // Object addresses held while worker exceptions move between threads.
    parallel_errors: Vec<usize>,
    #[cfg(feature = "devtools")]
    profile_peak: usize,
    allocations: u64,
    collections: u64,
    next_collection: usize,
    array_bytes_since_gc: usize,
    stress: bool,
}
