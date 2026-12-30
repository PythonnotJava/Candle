//! Callback-based Parallel standard library. Worker registration, exception
//! delivery and configuration are shared with parallel statements and Panum.
use super::*;
use std::sync::atomic::AtomicU64;

const DEFAULT_GRAIN: u64 = 2048;
const MAX_SUBTOTALS: u64 = 256;

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_parallel_max_workers() -> i64 {
    if IN_WORKER.get() {
        1
    } else {
        parallel_workers_for(usize::MAX) as i64
    }
}

#[derive(Clone, Copy)]
struct Chunks {
    start: i64,
    end: i64,
    grain: u64,
    count: u64,
}

impl Chunks {
    fn new(start: i64, end: i64, grain: i64, exact: bool) -> Result<Self, &'static str> {
        if grain < 0 || (exact && grain == 0) {
            return Err("Invalid parallel grain size");
        }
        let grain = if grain == 0 {
            DEFAULT_GRAIN
        } else {
            grain as u64
        };
        let length = if start < end { start.abs_diff(end) } else { 0 };
        Ok(Self {
            start,
            end,
            grain,
            count: length.div_ceil(grain),
        })
    }

    fn workers(self) -> usize {
        if IN_WORKER.get() {
            1
        } else {
            parallel_workers_for(usize::try_from(self.count).unwrap_or(usize::MAX))
        }
    }

    fn bounds(self, index: u64) -> (i64, i64) {
        // The start of any real chunk fits even if end-start overflows i64.
        let lo = self.start.saturating_add_unsigned(index * self.grain);
        (lo, self.end.min(lo.saturating_add_unsigned(self.grain)))
    }
}

fn dispatch(chunks: Chunks, task: impl Fn(i64, i64, &ParallelFailure) + Sync) {
    if chunks.count == 0 {
        return;
    }
    let next = AtomicU64::new(0);
    let result = run_parallel_team(chunks.workers(), |_, failure| {
        while !failure.is_cancelled() {
            safepoint_barrier_poll();
            // Saturate at count, including the full i64 range with grain 1.
            let Ok(index) = next.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                if n < chunks.count { Some(n + 1) } else { None }
            }) else {
                break;
            };
            let (lo, hi) = chunks.bounds(index);
            #[cfg(feature = "devtools")]
            let _span = devtools::scope("Range", lo, hi);
            task(lo, hi, failure);
            if candle_rt_exception_has() {
                failure.record();
                break;
            }
        }
    });
    if result.is_none() {
        set_typed_exception(TYPE_STATE_ERROR, "Could not start parallel workers");
    }
}

macro_rules! checked {
    ($expr:expr) => {
        match $expr {
            Ok(v) => v,
            Err(message) => {
                set_typed_exception(TYPE_RANGE_ERROR, message);
                return Default::default();
            }
        }
    };
}

// The standard library primitive table enforces the exact closure signatures.
// The caller roots each environment until the whole operation has joined.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_rt_parallel_for_range(
    start: i64,
    end: i64,
    grain: i64,
    body: *mut CandleObject,
) {
    let plan = checked!(Chunks::new(start, end, grain, false));
    let callback: extern "C" fn(usize, i64) = std::mem::transmute(checked!(parallel_closure(body)));
    let env = body as usize;
    dispatch(plan, |lo, hi, failure| {
        for (i, index) in (lo..hi).enumerate() {
            callback(env, index);
            if parallel_callback_stopped(i, Some(failure)) {
                break;
            }
        }
    });
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_rt_parallel_for_chunks(
    start: i64,
    end: i64,
    grain: i64,
    body: *mut CandleObject,
) {
    let plan = checked!(Chunks::new(start, end, grain, true));
    let callback: extern "C" fn(usize, i64, i64) =
        std::mem::transmute(checked!(parallel_closure(body)));
    let env = body as usize;
    dispatch(plan, |lo, hi, _| callback(env, lo, hi));
}

fn reduce<T: Copy + Send + Sync>(
    mut plan: Chunks,
    initial: T,
    map: impl Fn(i64) -> T + Sync,
    combine: impl Fn(T, T) -> T + Sync,
) -> T {
    if plan.count == 0 {
        return initial;
    }
    // Bound scratch memory even with a caller-provided grain of one. Grouping
    // and merge order do not change with the number of workers.
    if plan.count > MAX_SUBTOTALS {
        let len = plan.start.abs_diff(plan.end);
        plan.grain = len.div_ceil(MAX_SUBTOTALS);
        plan.count = len.div_ceil(plan.grain);
    }
    let workers = plan.workers();
    let parts = run_parallel_team(workers, |id, failure| {
        let first = id as u64 * plan.count / workers as u64;
        let last = (id + 1) as u64 * plan.count / workers as u64;
        let mut values = Vec::with_capacity((last - first) as usize);
        'blocks: for block in first..last {
            if failure.is_cancelled() {
                break;
            }
            safepoint_barrier_poll();
            let (lo, hi) = plan.bounds(block);
            #[cfg(feature = "devtools")]
            let _span = devtools::scope("Range", lo, hi);
            let mut value = map(lo);
            if parallel_callback_stopped(0, Some(failure)) {
                break;
            }
            for (i, index) in (lo + 1..hi).enumerate() {
                let next = map(index);
                if candle_rt_exception_has() {
                    failure.record();
                    break 'blocks;
                }
                value = combine(value, next);
                if parallel_callback_stopped(i, Some(failure)) {
                    break 'blocks;
                }
            }
            values.push(value);
        }
        values
    });
    let Some(parts) = parts else {
        set_typed_exception(TYPE_STATE_ERROR, "Could not start parallel workers");
        return initial;
    };
    if candle_rt_exception_has() {
        return initial;
    }
    let mut total = initial;
    for value in parts.into_iter().flatten() {
        total = combine(total, value);
        if candle_rt_exception_has() {
            return initial;
        }
    }
    total
}

macro_rules! reduction {
    ($name:ident,$t:ty) => {
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn $name(
            start: i64,
            end: i64,
            grain: i64,
            map: *mut CandleObject,
            combine: *mut CandleObject,
            initial: $t,
        ) -> $t {
            let plan = checked!(Chunks::new(start, end, grain, false));
            let eval: extern "C" fn(usize, i64) -> $t =
                std::mem::transmute(checked!(parallel_closure(map)));
            let merge: extern "C" fn(usize, $t, $t) -> $t =
                std::mem::transmute(checked!(parallel_closure(combine)));
            let (map_env, combine_env) = (map as usize, combine as usize);
            reduce(
                plan,
                initial,
                |i| eval(map_env, i),
                |x, y| merge(combine_env, x, y),
            )
        }
    };
}

reduction!(candle_rt_parallel_reduce_int, i64);
reduction!(candle_rt_parallel_reduce_double, f64);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunk_bounds_do_not_overflow() {
        let plan = Chunks::new(i64::MIN, i64::MAX, 1, true).unwrap();
        assert_eq!(plan.count, u64::MAX);
        assert_eq!(plan.bounds(0), (i64::MIN, i64::MIN + 1));
        assert_eq!(plan.bounds(plan.count - 1), (i64::MAX - 1, i64::MAX));
        let tail = Chunks::new(i64::MAX - 9, i64::MAX, 4, true).unwrap();
        assert_eq!(tail.bounds(2), (i64::MAX - 1, i64::MAX));
        assert_eq!(Chunks::new(10, 1, 0, false).unwrap().count, 0);
        assert!(Chunks::new(1, 10, 0, true).is_err());
        assert!(Chunks::new(1, 10, -1, false).is_err());
    }
}
