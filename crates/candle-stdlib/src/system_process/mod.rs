//! Process snapshots for the native runtime and interpreter.
//! A snapshot crosses the runtime boundary once. Only counter baselines are
//! retained between calls. Names, paths and credentials never enter the cache.

use std::{cell::RefCell, collections::HashMap, time::Instant};

#[cfg(windows)]
#[path = "windows.rs"]
mod platform;
#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod platform;

#[cfg(not(any(windows, target_os = "linux")))]
mod platform {
    pub fn snapshot(_: i64, _: bool) -> Result<Vec<super::Record>, i64> {
        Err(super::UNSUPPORTED)
    }
    pub fn cores() -> usize {
        1
    }
    pub fn control(_: u32, _: i64, _: i64, _: i64) -> i64 {
        super::UNSUPPORTED
    }
}

const UNSUPPORTED: i64 = -1;
const STALE: i64 = -2;
const PROTECTED: i64 = -3;
const INVALID: i64 = -4;

/// Metrics are signed so missing data remains distinct from zero activity.
struct Record {
    pid: i64,
    parent: i64,
    created: i64,
    started_ms: i64,
    name: String,
    path: String,
    user: String,
    command: String,
    threads: i64,
    handles: i64,
    session: i64,
    priority: i64,
    affinity: i64,
    resident: i64,
    peak: i64,
    private_bytes: i64,
    user_us: i64,
    kernel_us: i64,
    read: i64,
    write: i64,
    error: i64,
}

impl Record {
    fn new(pid: i64) -> Self {
        Self {
            pid,
            parent: -1,
            created: 0,
            started_ms: -1,
            name: String::new(),
            path: String::new(),
            user: String::new(),
            command: String::new(),
            threads: -1,
            handles: -1,
            session: -1,
            priority: -1,
            affinity: 0,
            resident: -1,
            peak: -1,
            private_bytes: -1,
            user_us: -1,
            kernel_us: -1,
            read: -1,
            write: -1,
            error: 0,
        }
    }

    fn counters(&self, at: Instant) -> Baseline {
        Baseline {
            at,
            created: self.created,
            cpu: self.user_us + self.kernel_us,
            read: self.read,
            write: self.write,
        }
    }
}

#[derive(Clone, Copy)]
struct Baseline {
    at: Instant,
    created: i64,
    cpu: i64,
    read: i64,
    write: i64,
}

impl Baseline {
    /// Basis points of total machine capacity, then bytes/s in either direction.
    fn rates(&self, previous: Option<Self>, cores: usize) -> [i64; 3] {
        let Some(prev) = previous.filter(|p| p.created > 0 && p.created == self.created) else {
            return [-1; 3];
        };
        let micros = self.at.saturating_duration_since(prev.at).as_micros();
        if micros == 0 {
            return [-1; 3];
        }
        let scaled = |value: i64, old: i64, scale: u128, divisor: u128| {
            if old < 0 || value < old {
                return -1;
            }
            ((value - old) as u128 * scale / divisor).min(i64::MAX as u128) as i64
        };
        [
            scaled(self.cpu, prev.cpu, 10_000, micros * cores.max(1) as u128).min(10_000),
            scaled(self.read, prev.read, 1_000_000, micros),
            scaled(self.write, prev.write, 1_000_000, micros),
        ]
    }
}

thread_local! {
    // A details pane must not alter the sampling interval of a process list.
    static LIST_BASELINE: RefCell<HashMap<i64, Baseline>> = RefCell::default();
    static FIND_BASELINE: RefCell<HashMap<i64, Baseline>> = RefCell::default();
}

/// Return the current host PID or -1 when process inspection is unavailable.
pub fn process_id() -> i64 {
    if cfg!(any(windows, target_os = "linux")) {
        i64::from(std::process::id())
    } else {
        UNSUPPORTED
    }
}

/// PID -1 captures all processes. Detail queries opt into paths, account name
/// and command line, which can be slow or contain application secrets.
pub fn process_snapshot(pid: i64, details: i64) -> String {
    if !(-1..=u32::MAX as i64).contains(&pid) || !matches!(details, 0 | 1) {
        return format!("[{INVALID},[]]");
    }
    let at = Instant::now();
    let records = match platform::snapshot(pid, details == 1) {
        Ok(records) => records,
        Err(code) => return format!("[{code},[]]"),
    };
    let cores = platform::cores();
    let cache = if pid < 0 {
        &LIST_BASELINE
    } else {
        &FIND_BASELINE
    };
    cache.with(|cell| {
        let mut prev = cell.borrow_mut();
        let mut next = HashMap::with_capacity(records.len());
        let mut rows = Vec::with_capacity(records.len());
        for p in records {
            let current = p.counters(at);
            let [cpu, read_rate, write_rate] = current.rates(prev.get(&p.pid).copied(), cores);
            if p.created > 0 {
                next.insert(p.pid, current);
            }
            // Matches ProcessInfo.decode in lib/process/info.candle. An array
            // avoids allocating and looking up 20 repeated keys per process.
            rows.push((
                p.name,
                p.path,
                p.user,
                p.command,
                [
                    p.pid,
                    p.parent,
                    p.created,
                    p.started_ms,
                    p.threads,
                    p.handles,
                    p.session,
                    p.priority,
                    p.affinity,
                    p.resident,
                    p.peak,
                    p.private_bytes,
                    p.user_us,
                    p.kernel_us,
                    p.read,
                    p.write,
                    p.error,
                    cpu,
                    read_rate,
                    write_rate,
                ],
            ));
        }
        if pid < 0 || prev.len() >= 4096 {
            *prev = next;
        } else {
            prev.remove(&pid);
            prev.extend(next);
        }
        serde_json::to_string(&(0, rows)).expect("strings and finite integers are JSON values")
    })
}

/// Control a specific process instance, never a PID alone. The platform must
/// use the same kernel handle for identity validation and mutation.
pub fn process_control(pid: i64, created: i64, op: i64, value: i64) -> i64 {
    let Ok(id) = u32::try_from(pid) else {
        return INVALID;
    };
    if id == 0 || !matches!(op, 0..=5) {
        return INVALID;
    }
    if created <= 0 {
        return STALE;
    }
    if op != 0 && (id == std::process::id() || id == 1 || (cfg!(windows) && id == 4)) {
        return PROTECTED;
    }
    platform::control(id, created, op, value)
}

#[cfg(test)]
mod tests;
