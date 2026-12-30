//! Dynamic section scheduling for a single invocation of a parallel block.
//! The mutex publishes the producer's writes to consumers. No queue lock is
//! held while running Candle code, including nested parallel regions.

use super::*;
use std::{cell::RefCell, sync::Condvar};

struct State {
    ready: VecDeque<usize>,
    waiters: Vec<Vec<usize>>,
    missing: Vec<usize>,
    running: usize,
    unclaimed: usize,
}

struct Sections {
    #[cfg(feature = "devtools")]
    start: u64,
    state: Mutex<State>,
    changed: Condvar,
}

impl Sections {
    fn new(count: usize, edges: &[u64]) -> Option<Self> {
        let mut missing = vec![0usize; count];
        let mut waiters = Vec::new();
        for &edge in edges {
            let signal = (edge >> 32) as usize;
            let task = edge as u32 as usize;
            // IDs are dense, and each referenced signal has at least one edge.
            if signal >= edges.len() || task >= count {
                return None;
            }
            if signal >= waiters.len() {
                waiters.resize_with(signal + 1, Vec::new);
            }
            waiters[signal].push(task);
            missing[task] += 1;
        }
        let ready = (0..count).filter(|&i| missing[i] == 0).collect();
        Some(Self {
            #[cfg(feature = "devtools")]
            start: devtools::now(),
            state: Mutex::new(State {
                ready,
                waiters,
                missing,
                running: 0,
                unclaimed: count,
            }),
            changed: Condvar::new(),
        })
    }

    fn publish(&self, signal: u32) {
        let mut state = self.state.lock().unwrap();
        let Some(waiters) = state.waiters.get_mut(signal as usize) else {
            return;
        };
        #[cfg(feature = "devtools")]
        devtools::signal(signal);
        let mut released = 0;
        // Take once so even a repeated notification cannot run a task twice.
        for index in std::mem::take(waiters) {
            #[cfg(feature = "devtools")]
            devtools::waiting(self.start, signal, index);
            state.missing[index] -= 1;
            if state.missing[index] == 0 {
                state.ready.push_back(index);
                released += 1;
            }
        }
        drop(state);
        for _ in 0..released {
            self.changed.notify_one();
        }
    }

    fn claim(&self, failure: &ParallelFailure) -> Option<usize> {
        let mut state = self.state.lock().unwrap();
        loop {
            if failure.is_cancelled() {
                return None;
            }
            if let Some(task) = state.ready.pop_front() {
                state.running += 1;
                state.unclaimed -= 1;
                return Some(task);
            }
            if state.running == 0 || state.unclaimed == 0 {
                return None;
            }
            // Idle workers must not count towards a GC safepoint barrier.
            state = blocking_io(|| self.changed.wait(state).unwrap());
        }
    }

    fn finish(&self, failure: &ParallelFailure) {
        let mut state = self.state.lock().unwrap();
        state.running -= 1;
        if state.running == 0 || failure.is_cancelled() {
            self.changed.notify_all();
        }
    }
}

thread_local! {
    static ACTIVE: RefCell<Option<Arc<Sections>>> = const { RefCell::new(None) };
}

// Preserve a parent region when nested work runs inline on one worker.
struct Binding(Option<Arc<Sections>>);
impl Drop for Binding {
    fn drop(&mut self) {
        ACTIVE.replace(self.0.take());
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_parallel_signal(signal: u32) {
    ACTIVE.with_borrow(|slot| {
        if let Some(sections) = slot {
            sections.publish(signal);
        }
    });
}

pub(super) fn run(tasks: &[(usize, usize)], edges: &[u64], workers: usize) -> bool {
    let Some(sections) = Sections::new(tasks.len(), edges).map(Arc::new) else {
        return false;
    };
    let team = run_parallel_team(workers, |_, failure| {
        let _binding = Binding(ACTIVE.replace(Some(sections.clone())));
        while let Some(index) = sections.claim(failure) {
            safepoint_barrier_poll();
            if !failure.is_cancelled() {
                let (address, environment) = tasks[index];
                // SAFETY: the caller supplies an array of section entry points
                // with the Candle closure ABI, valid through this team's join.
                let task: unsafe extern "C" fn(*mut CandleObject) =
                    unsafe { std::mem::transmute(address) };
                #[cfg(feature = "devtools")]
                let _duration = devtools::scope("Section", index as i64, 0);
                unsafe { task(environment as *mut CandleObject) };
                if candle_rt_exception_has() {
                    failure.record();
                }
            }
            sections.finish(failure);
        }
    });
    if team.is_none() {
        return false;
    }
    if sections.state.lock().unwrap().unclaimed != 0 && !candle_rt_exception_has() {
        set_typed_exception(
            TYPE_STATE_ERROR,
            "parallel section ended without publishing a required signal",
        );
    }
    true
}

/// Execute a section graph. Each i64 packs a signal ID in the upper 32 bits
/// and the zero-based consumer index in the lower 32 bits.
///
/// # Safety
/// The task and environment arrays contain count entries with the same ABI
/// and lifetime as candle_rt_parallel_run. Edges contains edge_count u64s.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_rt_parallel_run_deps(
    tasks: *const *const c_void,
    environments: *const *const c_void,
    count: i64,
    edges: *const u64,
    edge_count: i64,
) -> bool {
    let Some(tasks) = (unsafe { section_tasks(tasks, environments, count) }) else {
        return false;
    };
    let Ok(len) = usize::try_from(edge_count) else {
        return false;
    };
    if edges.is_null() || len == 0 || tasks.is_empty() {
        return false;
    }
    // SAFETY: edge_count entries remain live until the generated caller returns.
    let edges = unsafe { slice::from_raw_parts(edges, len) };
    run(&tasks, edges, parallel_workers_for(tasks.len()))
}
