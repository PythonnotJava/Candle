//! System sampling shared by the interpreter and the native runtime.
//! A reader owns its history. Background producers only exchange owned Rust
//! strings with consumers, never pointers into the Candle heap.
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    collections::HashMap,
    sync::{Arc, LazyLock, Mutex, mpsc},
    time::{Duration, Instant},
};

#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as platform;

#[cfg(not(windows))]
mod platform {
    use super::*;
    pub fn identity() -> Identity {
        Identity {
            logical: std::thread::available_parallelism().map_or(0, usize::from),
            ..Default::default()
        }
    }
    pub fn uptime() -> i64 {
        -1
    }
    pub fn collect(_: &Identity, _: i64) -> Sample {
        Sample::default()
    }
}

#[derive(Default)]
struct Identity {
    version: String,
    hostname: String,
    cpu: String,
    logical: usize,
    physical: usize,
}
static ID: LazyLock<Identity> = LazyLock::new(platform::identity);

#[derive(Default, Clone, Copy)]
struct CpuTime {
    busy: u64,
    total: u64,
}

#[derive(Default)]
struct Volume {
    name: String,
    fs: String,
    label: String,
    id: u32,
    total: i64,
    free: i64,
    available: i64,
    counters: Option<Io>,
}

#[derive(Clone, Copy)]
struct Io {
    read: i64,
    written: i64,
    idle: i64,
    time: i64,
    queue: u32,
    read_time: i64,
    write_time: i64,
    reads: u32,
    writes: u32,
}

struct Adapter {
    id: u64,
    index: u32,
    name: String,
    description: String,
    up: bool,
    loopback: bool,
    mtu: u32,
    received: i64,
    sent: i64,
    rx_bps: i64,
    tx_bps: i64,
}

#[derive(Default)]
struct Sample {
    memory: Value,
    total: CpuTime,
    cores: Vec<CpuTime>,
    frequency: i64,
    max_frequency: i64,
    volumes: Vec<Volume>,
    interfaces: Vec<Adapter>,
    errors: Vec<&'static str>,
}

fn percent(current: CpuTime, old: Option<CpuTime>) -> f64 {
    let Some(old) = old else { return -1.0 };
    if current.total <= old.total || current.busy < old.busy {
        return -1.0;
    }
    ((current.busy - old.busy) as f64 * 100.0 / (current.total - old.total) as f64).min(100.0)
}

/// Breaking a sampling sequence (new device, reset, or unavailable counter)
/// invalidates exactly the next rate. A measured zero remains a real zero.
fn rate(current: i64, old: Option<i64>, seconds: f64) -> f64 {
    match old {
        Some(old) if old >= 0 && current >= old && seconds > 0.0 => {
            (current - old) as f64 / seconds
        }
        _ => -1.0,
    }
}

fn disk_metrics(current: Option<Io>, old: Option<Io>) -> (f64, f64) {
    let (Some(a), Some(b)) = (current, old) else {
        return (-1.0, -1.0);
    };
    let activity = if a.time > b.time && a.idle >= b.idle {
        (100.0 - (a.idle - b.idle) as f64 * 100.0 / (a.time - b.time) as f64).clamp(0.0, 100.0)
    } else {
        -1.0
    };
    let response = if a.reads >= b.reads
        && a.writes >= b.writes
        && a.read_time >= b.read_time
        && a.write_time >= b.write_time
    {
        let requests = (a.reads - b.reads) as f64 + (a.writes - b.writes) as f64;
        if requests == 0.0 {
            -1.0
        } else {
            ((a.read_time - b.read_time) as f64 + (a.write_time - b.write_time) as f64)
                / (10_000.0 * requests)
        }
    } else {
        -1.0
    };
    (activity, response)
}

#[derive(Default)]
struct Reader {
    previous: Option<(Instant, Sample)>,
    sequence: i64,
}

impl Reader {
    fn read(&mut self, mask: i64) -> String {
        let sample = platform::collect(&ID, mask);
        let now = Instant::now();
        let seconds = self
            .previous
            .as_ref()
            .map_or(0.0, |(t, _)| now.duration_since(*t).as_secs_f64());
        let old = self.previous.as_ref().map(|(_, s)| s);
        self.sequence += 1;
        let cores: Vec<_> = sample
            .cores
            .iter()
            .enumerate()
            .map(|(i, &v)| percent(v, old.and_then(|s| s.cores.get(i).copied())))
            .collect();
        let disks: Vec<_> = sample.volumes.iter().map(|d| {
            let prior = old.and_then(|s| s.volumes.iter().find(|v| v.id == d.id && v.name == d.name)).and_then(|v| v.counters);
            let read = d.counters.map_or(-1, |v| v.read);
            let written = d.counters.map_or(-1, |v| v.written);
            let (active, response) = disk_metrics(d.counters, prior);
            json!({"name": d.name, "fileSystem":d.fs, "label":d.label, "total":d.total, "free":d.free,
                "available": d.available, "readBytes":read, "writeBytes":written,
                "readSpeed":rate(read,prior.map(|v|v.read),seconds),
                "writeSpeed":rate(written,prior.map(|v|v.written),seconds),
                "activePercent":active, "responseMs":response,
                "queueDepth":d.counters.map_or(-1, |v|v.queue as i64)})
        }).collect();
        let network: Vec<_> = sample
            .interfaces
            .iter()
            .map(|d| {
                let prior = old.and_then(|s| s.interfaces.iter().find(|v| v.id == d.id));
                json!({"index":d.index, "name":d.name, "description":d.description,
                "up":d.up, "loopback":d.loopback, "mtu":d.mtu, "received":d.received, "sent":d.sent,
                "receiveSpeed":rate(d.received,prior.map(|v|v.received),seconds),
                "sendSpeed":rate(d.sent,prior.map(|v|v.sent),seconds),
                "receiveLinkBps":d.rx_bps,"sendLinkBps":d.tx_bps})
            })
            .collect();
        let output = json!({
            "uptime": platform::uptime(), "sequence": self.sequence, "intervalMs": seconds * 1000.0,
            "cpu":{"name": ID.cpu, "logicalCores": ID.logical, "physicalCores": ID.physical,
                   "usage":percent(sample.total,old.map(|s|s.total)), "coreUsage":cores,
                   "frequencyMHz": sample.frequency, "maxFrequencyMHz":sample.max_frequency},
            "memory":sample.memory, "disks":disks, "interfaces":network, "errors":sample.errors,
        })
        .to_string();
        self.previous = Some((now, sample));
        output
    }
}

pub fn csys_info(field: i64) -> String {
    match field {
        0 => std::env::consts::OS.into(),
        1 => std::env::consts::ARCH.into(),
        2 => ID.version.clone(),
        3 => ID.hostname.clone(),
        _ => String::new(),
    }
}
pub fn csys_uptime() -> i64 {
    platform::uptime()
}
pub fn csys_supported() -> bool {
    cfg!(windows)
}

// Synchronous reads of the same group use a per-thread baseline. A call for
// memory alone cannot reset the counters used by a full system dashboard.
thread_local! {
    static READERS: RefCell<HashMap<i64, Reader>> = RefCell::new(HashMap::new());
}
pub fn csys_snapshot(mask: i64) -> String {
    if !csys_supported() || !(1..=15).contains(&mask) {
        return String::new();
    }
    READERS.with(|readers| readers.borrow_mut().entry(mask).or_default().read(mask))
}

type Slot = Arc<Mutex<Option<String>>>;
struct Monitor {
    latest: Slot,
    stop: mpsc::Sender<()>,
    worker: std::thread::JoinHandle<()>,
}

static MONITORS: LazyLock<Mutex<HashMap<i64, Monitor>>> = LazyLock::new(Default::default);
pub fn csys_start(ms: i64, mask: i64) -> i64 {
    if !csys_supported() || !(1..=15).contains(&mask) {
        return 0;
    }
    let mut reader = Reader::default();
    start_monitor(ms, "candle-system", move || reader.read(mask))
}

/// Use a separate entry point so a metrics-only executable does not reference
/// the process enumerator. The worker owns its thread-local CPU/I/O history.
pub fn csys_process_start(ms: i64) -> i64 {
    if crate::system_process::process_id() <= 0 {
        return 0;
    }
    start_monitor(ms, "candle-process", || {
        crate::system_process::process_snapshot(-1, 0)
    })
}

fn start_monitor(ms: i64, name: &str, mut sample: impl FnMut() -> String + Send + 'static) -> i64 {
    use std::sync::atomic::{AtomicI64, Ordering};
    static NEXT: AtomicI64 = AtomicI64::new(1);
    if !(50..=3_600_000).contains(&ms) {
        return 0;
    }
    let mut monitors = MONITORS.lock().unwrap();
    if monitors.len() >= 32 {
        return 0;
    }
    let latest = Slot::default();
    let out = Arc::clone(&latest);
    let (stop, signals) = mpsc::channel();
    let period = Duration::from_millis(ms as u64);
    let worker = std::thread::Builder::new()
        .name(name.into())
        .spawn(move || {
            loop {
                let start = Instant::now();
                let data = sample();
                *out.lock().unwrap() = Some(data);
                let wait = period.checked_sub(start.elapsed()).unwrap_or(period);
                if !matches!(
                    signals.recv_timeout(wait),
                    Err(mpsc::RecvTimeoutError::Timeout)
                ) {
                    break;
                }
            }
        });
    let Ok(worker) = worker else { return 0 };
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    monitors.insert(
        id,
        Monitor {
            latest,
            stop,
            worker,
        },
    );
    id
}
pub fn csys_poll(id: i64) -> String {
    let map = MONITORS.lock().unwrap();
    let Some(monitor) = map.get(&id) else {
        return String::new();
    };
    monitor.latest.lock().unwrap().take().unwrap_or_default()
}
pub fn csys_close(id: i64) -> bool {
    let removed = MONITORS.lock().unwrap().remove(&id);
    let Some(monitor) = removed else { return false };
    let _ = monitor.stop.send(());
    monitor.worker.join().is_ok()
}

#[macro_export]
macro_rules! system_abi {
    ($bind:ident) => {
        $bind! { system;
            csys_info(field:I)->S;
            csys_uptime()->I;
            csys_supported()->B;
            csys_snapshot(mask:I)->S;
            csys_start(ms:I,mask:I)->I;
            csys_process_start(ms:I)->I;
            csys_poll(id:I)->S;
            csys_close(id:I)->B;
        }
        $bind! { system_process;
            process_id()->I;
            process_snapshot(pid:I,details:I)->S;
            process_control(pid:I,created:I,op:I,value:I)->I;
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_false_rates() {
        assert_eq!(rate(24, None, 0.5), -1.0);
        assert_eq!(rate(23, Some(24), 1.0), -1.0);
        assert_eq!(rate(23, Some(23), 1.0), 0.0);
        assert_eq!(rate(24, Some(4), 0.5), 40.0);
        assert_eq!(rate(24, Some(4), 0.0), -1.0);
        let old = CpuTime {
            total: 400,
            busy: 200,
        };
        assert_eq!(
            percent(
                CpuTime {
                    total: 600,
                    busy: 250
                },
                Some(old)
            ),
            25.0
        );
        assert_eq!(percent(old, Some(old)), -1.0);
    }
    #[test]
    fn invalid_ids_and_intervals() {
        assert_eq!(csys_start(-1, 15), 0);
        assert_eq!(csys_start(100, 16), 0);
        assert_eq!(csys_process_start(49), 0);
        assert!(!csys_close(-8));
        assert_eq!(csys_poll(0), "");
    }
    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn process_sampler_is_independent_and_closes_promptly() {
        let id = csys_process_start(3_600_000);
        assert!(id > 0);
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let raw = csys_poll(id);
            if !raw.is_empty() {
                let data: Value = serde_json::from_str(&raw).unwrap();
                assert_eq!(data[0], 0);
                let rows = data[1].as_array().unwrap();
                assert!(rows.iter().any(|r| r[4][0] == std::process::id()));
                assert!(rows.iter().all(|r| r[3] == ""));
                break;
            }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(csys_close(id));
        assert_eq!(csys_poll(id), "");
    }
    #[cfg(windows)]
    #[test]
    fn collect_and_cancel() {
        let mut reader = Reader::default();
        let data: Value = serde_json::from_str(&reader.read(15)).unwrap();
        assert!(data["memory"]["total"].as_i64().unwrap() > 0);
        assert!(data["cpu"]["logicalCores"].as_i64().unwrap() > 0);
        assert_eq!(data["cpu"]["usage"], -1.0);
        let id = csys_start(3_600_000, 3);
        assert!(id > 0);
        let deadline = Instant::now() + Duration::from_secs(5);
        while csys_poll(id).is_empty() {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(csys_poll(id).is_empty());
        assert!(csys_close(id));
        assert!(!csys_close(id));
    }
}
