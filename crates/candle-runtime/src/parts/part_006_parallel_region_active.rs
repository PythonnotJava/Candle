fn parallel_region_active() -> bool {
    ACTIVE_PARALLEL_REGIONS.load(Ordering::SeqCst) != 0
}

// A collection must stop *all* teams sharing the heap, including nested
// regions. Count workers while they can mutate roots, excluding parked and
// retired workers. The lock order is always RUNNING_WORKERS then heap.
static GC_SAFEPOINT_REQUESTED: AtomicBool = AtomicBool::new(false);
static RUNNING_WORKERS: Mutex<usize> = Mutex::new(0);
static WORKERS_RESUME: std::sync::Condvar = std::sync::Condvar::new();

// Register each active worker's stack once, lazily. Pushing and popping slots
// then touches only a private vector. The collector visits these vectors while
// all workers are parked. Never hold a vector lock when acquiring the heap.
type WorkerRoots = Arc<Mutex<Vec<usize>>>;

thread_local! {
    static IN_WORKER: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static WORKER_ROOTS: std::cell::RefCell<Option<WorkerRoots>> = const { std::cell::RefCell::new(None) };
    // Reuse dedicated threads for consecutive regions of the same size.
    // Never submit nested teams to a pool that may be waiting on its own jobs.
    static PARALLEL_POOL: std::cell::RefCell<Option<rayon::ThreadPool>> =
        const { std::cell::RefCell::new(None) };
}

struct WorkerGuard(bool);
