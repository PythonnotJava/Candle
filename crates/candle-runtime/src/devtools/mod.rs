//! Profiling-only runtime. Normal SDK archives contain none of these probes.
//! Capture names and timing, never process arguments, strings or raw addresses.
mod report;
mod snapshot;

use super::{CandleObject, Heap};
use std::{
    cell::{Cell, OnceCell},
    collections::HashMap,
    path::PathBuf,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicUsize, Ordering},
    },
    time::Instant,
};

static SESSION: OnceLock<Session> = OnceLock::new();
const MAX_NODES: usize = 24_000;
const MAX_FUTURES: usize = 100_000;
type SpanNs = u64;

struct Session {
    start: Instant,
    cpu_start: u64,
    out: PathBuf,
    names: Vec<String>,
    lanes: Mutex<Vec<Arc<Mutex<Lane>>>>,
    nodes: AtomicUsize,
    serial: AtomicUsize,
    teams: AtomicUsize,
    labels: Mutex<std::collections::BTreeMap<(usize, u32), String>>,
    log: Mutex<Vec<Event>>,
    attempted: AtomicUsize,
    limit: usize,
    futures: Mutex<HashMap<usize, Future>>,
    gc: Mutex<Gc>,
}
#[derive(Default)]
struct Gc {
    freed: usize,
    pause: u64,
    last: HashMap<u32, usize>,
}

#[derive(Copy, Clone)]
struct Future {
    id: usize,
    start: u64,
    suspended: Option<(u64, usize)>,
}

#[derive(Copy, Clone, Default)]
struct Cost {
    calls: u64,
    total: u64,
    own: u64,
    max: u64,
}
impl Cost {
    fn record(&mut self, ns: u64, children: u64) {
        self.calls += 1;
        self.total += ns;
        self.own += ns.saturating_sub(children);
        self.max = self.max.max(ns);
    }
}

struct Call {
    id: u32,
    node: usize,
    start: u64,
    children: u64,
    frame: bool,
}
struct Node {
    parent: usize,
    id: u32,
    total: u64,
    count: u64,
}
#[derive(Default)]
struct Lane {
    index: usize,
    costs: HashMap<u32, Cost>,
    tree: Vec<Node>,
    paths: HashMap<(usize, u32), usize>,
    stack: Vec<Call>,
    frame: Option<(usize, usize)>,
}

struct Event {
    kind: &'static str,
    lane: usize,
    start: u64,
    duration: u64,
    group: usize,
    a: i64,
    b: i64,
}

thread_local! {
    static LOCAL: OnceCell<Arc<Mutex<Lane>>> = const { OnceCell::new() };
    static LANE: Cell<usize> = const { Cell::new(0) };
    static REGION: Cell<usize> = const { Cell::new(0) };
}

impl Session {
    fn now(&self) -> u64 {
        self.start.elapsed().as_nanos() as u64
    }
    fn next(&self) -> usize {
        self.serial.fetch_add(1, Ordering::Relaxed) + 1
    }
    fn with_lane<T>(&self, f: impl FnOnce(&mut Lane) -> T) -> T {
        LOCAL.with(|local| {
            let lane = local.get_or_init(|| {
                let mut lanes = self.lanes.lock().unwrap();
                let index = lanes.len() + 1;
                LANE.set(index);
                let lane = Arc::new(Mutex::new(Lane {
                    index,
                    ..Lane::default()
                }));
                lanes.push(lane.clone());
                lane
            });
            f(&mut lane.lock().unwrap())
        })
    }
    fn event(&self, kind: &'static str, start: u64, end: u64, group: usize, a: i64, b: i64) {
        if self.attempted.fetch_add(1, Ordering::Relaxed) >= self.limit {
            return;
        }
        let lane = if LANE.get() == 0 {
            self.with_lane(|l| l.index)
        } else {
            LANE.get()
        };
        self.log.lock().unwrap().push(Event {
            kind,
            lane,
            start,
            duration: end.saturating_sub(start),
            group,
            a,
            b,
        });
    }
    fn instant(&self, kind: &'static str, group: usize, a: i64, b: i64) {
        let t = self.now();
        self.event(kind, t, t, group, a, b);
    }
}

/// The startup hook receives a length-checked, static UTF-8 table emitted by candlec.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_dev_init(data: *const u8, len: u64) {
    let Some(out) = std::env::var_os("CANDLE_PROFILE_PATH") else {
        return;
    };
    if data.is_null() || len > 128 * 1024 * 1024 {
        return;
    }
    let bytes = unsafe { std::slice::from_raw_parts(data, len as usize) };
    let names = String::from_utf8_lossy(bytes)
        .lines()
        .map(str::to_owned)
        .collect();
    let limit = std::env::var("CANDLE_PROFILE_EVENTS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(24000usize)
        .clamp(64, 100_000);
    let cpu_start = report::process().0;
    let _ = SESSION.set(Session {
        names,
        limit,
        cpu_start,
        out: out.into(),
        log: Mutex::default(),
        nodes: AtomicUsize::new(0),
        lanes: Mutex::default(),
        serial: AtomicUsize::new(0),
        teams: AtomicUsize::new(0),
        labels: Mutex::default(),
        attempted: AtomicUsize::new(0),
        futures: Mutex::default(),
        gc: Mutex::default(),
        start: Instant::now(),
    });
    if let Some(s) = SESSION.get() {
        s.with_lane(|_| ());
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_dev_enter(id: u32) {
    let Some(s) = SESSION.get() else { return };
    s.with_lane(|l| {
        let name = s.names.get(id as usize).map(String::as_str).unwrap_or("");
        let parent = l.stack.last().map_or(0, |p| p.node);
        let frame = l.stack.last().is_some_and(|p| {
            s.names
                .get(p.id as usize)
                .is_some_and(|n| n == "grandeur_run")
        });
        if frame {
            l.frame = Some((0, 0))
        }
        if let Some((calls, draws)) = l.frame.as_mut() {
            if name.starts_with("grandeur_") {
                *calls += 1;
                if matches!(
                    name,
                    "grandeur_fill"
                        | "grandeur_stroke"
                        | "grandeur_line"
                        | "grandeur_image"
                        | "grandeur_text"
                        | "grandeur_text_baseline"
                        | "grandeur_background"
                        | "grandeur_circle"
                        | "grandeur_path_fill"
                        | "grandeur_path_stroke"
                        | "grandeur_scene3d"
                ) {
                    *draws += 1;
                }
            }
        }
        let node = if parent == usize::MAX {
            usize::MAX
        } else if let Some(&v) = l.paths.get(&(parent, id)) {
            v
        } else if s.nodes.fetch_add(1, Ordering::Relaxed) < MAX_NODES {
            l.tree.push(Node {
                parent,
                id,
                total: 0,
                count: 0,
            });
            let n = l.tree.len();
            l.paths.insert((parent, id), n);
            n
        } else {
            usize::MAX
        };
        l.stack.push(Call {
            id,
            node,
            start: s.now(),
            children: 0,
            frame,
        });
    });
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_dev_leave() {
    let Some(s) = SESSION.get() else { return };
    let now = s.now();
    s.with_lane(|l| {
        let Some(call) = l.stack.pop() else { return };
        let ns = now.saturating_sub(call.start);
        l.costs
            .entry(call.id)
            .or_default()
            .record(ns, call.children);
        if let Some(parent) = l.stack.last_mut() {
            parent.children += ns
        }
        if call.node != usize::MAX {
            let node = &mut l.tree[call.node - 1];
            node.total += ns;
            node.count += 1;
        }
        if call.frame {
            let (api, draws) = l.frame.take().unwrap_or_default();
            s.event("Frame", call.start, now, 0, api as i64, draws as i64);
        }
    });
}

pub(super) struct Scope {
    kind: &'static str,
    start: SpanNs,
    group: usize,
    a: i64,
    b: i64,
    restore: Option<usize>,
}
impl Scope {
    pub(super) fn id(&self) -> usize {
        self.group
    }
}
impl Drop for Scope {
    fn drop(&mut self) {
        if let Some(s) = SESSION.get() {
            s.event(self.kind, self.start, s.now(), self.group, self.a, self.b);
        }
        if let Some(old) = self.restore {
            REGION.set(old);
        }
    }
}
pub(super) fn scope(kind: &'static str, a: i64, b: i64) -> Scope {
    Scope {
        kind,
        start: now(),
        group: REGION.get(),
        a,
        b,
        restore: None,
    }
}
pub(super) fn team(workers: usize) -> Scope {
    let mut g = scope("Team", workers as i64, REGION.get() as i64);
    if let Some(s) = SESSION.get() {
        g.group = s.teams.fetch_add(1, Ordering::Relaxed) + 1;
    }
    g
}
pub(super) fn worker(group: usize, index: usize) -> Scope {
    let old = REGION.replace(group);
    let mut g = scope("Worker", index as i64, 0);
    g.restore = Some(old);
    g
}
/// # Safety
/// The compiler passes a live UTF-8 constant with the given byte length.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_dev_label(signal: u32, data: *const u8, len: u64) {
    let Some(s) = SESSION.get() else { return };
    if data.is_null() || len > 4096 || s.attempted.load(Ordering::Relaxed) >= s.limit {
        return;
    }
    let name = unsafe { std::slice::from_raw_parts(data, len as usize) };
    s.labels.lock().unwrap().insert(
        (REGION.get(), signal),
        String::from_utf8_lossy(name).into_owned(),
    );
}
pub(super) fn waiting(start: u64, signal: u32, section: usize) {
    if let Some(s) = SESSION.get() {
        s.event(
            "Dependency",
            start,
            s.now(),
            REGION.get(),
            section as i64,
            signal as i64,
        );
    }
}
pub(super) fn signal(signal: u32) {
    if let Some(s) = SESSION.get() {
        s.instant("Signal", REGION.get(), signal as i64, 0);
    }
}
pub(super) fn now() -> u64 {
    SESSION.get().map_or(0, Session::now)
}

pub(super) fn register_future(ptr: *mut CandleObject) {
    if let Some(s) = SESSION.get() {
        let mut map = s.futures.lock().unwrap();
        if map.len() < MAX_FUTURES || map.contains_key(&(ptr as usize)) {
            let f = Future {
                id: s.next(),
                start: s.now(),
                suspended: None,
            };
            map.insert(ptr as usize, f);
            s.event("Future", f.start, f.start, f.id, 0, 0);
        } else {
            s.attempted.fetch_add(1, Ordering::Relaxed);
        }
    }
}
pub(super) fn future(ptr: *mut CandleObject, kind: &'static str, detail: i64) {
    let Some(s) = SESSION.get() else { return };
    let mut map = s.futures.lock().unwrap();
    let Some(f) = map.get_mut(&(ptr as usize)) else {
        return;
    };
    let now = s.now();
    if kind == "Complete" || kind == "Fail" {
        s.event(kind, f.start, now, f.id, 0, 0);
        map.remove(&(ptr as usize));
    } else {
        if kind == "Resume" {
            if let Some((since, other)) = f.suspended.take() {
                s.event("Await", since, now, f.id, other as i64, 0);
            }
        }
        s.event(kind, now, now, f.id, detail, 0);
    }
}
pub(super) fn suspend(owner: *mut CandleObject, awaited: *mut CandleObject, state: i64) {
    let Some(s) = SESSION.get() else { return };
    let mut map = s.futures.lock().unwrap();
    let other = map.get(&(awaited as usize)).map_or(0, |f| f.id);
    if let Some(f) = map.get_mut(&(owner as usize)) {
        let now = s.now();
        f.suspended = Some((now, other));
        s.event("Suspend", now, now, f.id, other as i64, state);
    }
}

pub(super) fn collected(start: u64, before: usize, heap: &Heap) {
    if let Some(s) = SESSION.get() {
        let end = s.now();
        let after = heap.objects.len();
        s.event("GC", start, end, 0, before as i64, after as i64);
        let mut gc = s.gc.lock().unwrap();
        gc.freed += before - after;
        gc.pause += end.saturating_sub(start);
        gc.last.clear();
        for &addr in &heap.objects {
            // SAFETY: the collector owns the live object list at this safepoint.
            let ty = unsafe { (*(addr as *const CandleObject)).type_id };
            *gc.last.entry(ty).or_default() += 1;
        }
        s.futures
            .lock()
            .unwrap()
            .retain(|ptr, _| heap.object_set.contains(ptr));
    }
}

pub(super) fn finish(heap: &Heap) {
    if let Some(s) = SESSION.get() {
        let wall = s.now();
        if let Err(err) = report::write(s, heap, wall) {
            eprintln!("Candle DevTools could not write the recording: {err}");
        }
    }
}
