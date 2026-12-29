use super::*;
use std::cell::RefCell;
use std::collections::HashMap;

pub type Callback<'a> = dyn Fn(i64, i64, i64) -> Result<i64, String> + 'a;
scoped_tls_hkt::scoped_thread_local!(static CALLBACK: for<'a> &'a Callback<'a>);
thread_local! {
    static ACTIVE: RefCell<Vec<usize>> = const { RefCell::new(Vec::new()) };
}

/// Per-store state. Host services receive only this state and the calling guest memory.
pub(super) struct Host {
    limits: StoreLimits,
    pub(super) stdout: Vec<u8>,
    pub(super) stderr: Vec<u8>,
    pub(super) exit: Option<i32>,
    pub(super) closed: [bool; 2],
    pub(super) args: Arc<Vec<String>>,
}

pub(super) struct Worker {
    pub(super) store: Store<Host>,
    pub(super) instance: Instance,
    fuel: u64,
    timeout: u64,
}
pub(super) struct Pool {
    free: Mutex<Vec<Worker>>,
    available: Condvar,
    size: usize,
}

/// Return the store even after a trap or a host callback error.
struct Lease<'a> {
    pool: &'a Pool,
    worker: Option<Worker>,
}
impl Drop for Lease<'_> {
    fn drop(&mut self) {
        ACTIVE.with(|active| {
            active.borrow_mut().pop();
        });
        if let Some(worker) = self.worker.take() {
            let mut free = self.pool.free.lock().unwrap_or_else(|p| p.into_inner());
            free.push(worker);
            self.pool.available.notify_one();
        }
    }
}
impl Pool {
    pub(super) fn with<T>(
        &self,
        single: bool,
        op: impl FnOnce(&mut Worker) -> Result<T>,
    ) -> Result<T> {
        ensure!(
            !single || self.size == 1,
            "memory and globals require a single instance"
        );
        let id = std::ptr::from_ref(self) as usize;
        let nested = ACTIVE.with(|active| !active.borrow().is_empty());
        let mut free = self
            .free
            .lock()
            .map_err(|_| anyhow!("instance pool unavailable"))?;
        if nested {
            ensure!(
                !ACTIVE.with(|active| active.borrow().contains(&id)) && !free.is_empty(),
                "recursive or blocked WebAssembly call from a host function"
            );
        }
        while free.is_empty() {
            free = self
                .available
                .wait(free)
                .map_err(|_| anyhow!("instance pool unavailable"))?;
        }
        let worker = free.pop();
        drop(free);
        ACTIVE.with(|active| active.borrow_mut().push(id));
        let mut lease = Lease { pool: self, worker };
        op(lease.worker.as_mut().unwrap())
    }
}
fn prepare(store: &mut Store<Host>, fuel: u64, timeout: u64) -> Result<Option<Timer>> {
    let timer = Timer::start(timeout)?;
    store.set_fuel(fuel)?;
    store.set_epoch_deadline(if timeout == 0 {
        u64::MAX / 2
    } else {
        timeout.div_ceil(EPOCH_MS) + 1
    });
    Ok(timer)
}

/// Register only explicitly named numeric functions, with no ambient OS access.
fn imports(module: &Module, names: &str, wasi: u64) -> Result<Linker<Host>> {
    let mut linker = Linker::new(module.engine());
    if wasi != 0 {
        host::install(&mut linker, wasi == 3)?;
    }
    let mut registered = HashMap::new();
    for (idx, item) in names.lines().enumerate() {
        let (ns, name) = item.split_once('\t').context("invalid host import")?;
        ensure!(
            registered.insert((ns, name), idx).is_none(),
            "duplicate host binding {ns}.{name}"
        );
    }
    let mut defined = std::collections::HashSet::new();
    for import in module.imports() {
        let ns = import.module();
        let name = import.name();
        if wasi != 0 && ns == "wasi_snapshot_preview1" {
            continue;
        }
        if !defined.insert((ns.to_owned(), name.to_owned())) {
            continue;
        }
        let slot = *registered
            .get(&(ns, name))
            .with_context(|| format!("missing import {ns}.{name}"))? as i64;
        let ExternType::Func(ty) = import.ty() else {
            bail!("expected function import {ns}.{name}")
        };
        ensure!(
            ty.params().len() <= 2
                && ty.results().len() <= 1
                && ty
                    .params()
                    .chain(ty.results())
                    .all(|t| matches!(t, ValType::I32 | ValType::I64)),
            "host binding {ns}.{name} requires at most two integer inputs and one integer result"
        );
        let ret = ty.results().next();
        linker.func_new(ns, name, ty, move |_, args, out| {
            ensure!(CALLBACK.is_set(), "missing host callback scope");
            let mut x = [0; 2];
            for (i, a) in args.iter().enumerate() {
                x[i] = scalar(a)?.bits;
            }
            let n = CALLBACK
                .with(|cb| cb(slot, x[0], x[1]))
                .map_err(|e| anyhow!("{e}"))?;
            if let Some(t) = &ret {
                out[0] = from_raw(t, n)?;
            }
            Ok(())
        })?;
    }
    Ok(linker)
}

/// Snapshot configuration, resolve imports and run start functions under the same limits as calls.
pub fn cw_instantiate(
    m: &Resource,
    settings: &[u64],
    bindings: &str,
    argv: &str,
    callback: &Callback<'_>,
) -> Resource {
    Resource::make(|| {
        let module = m.module()?;
        let &[limit, fuel, ms, workers, wasi, table] = settings else {
            bail!("invalid WasmConfig")
        };
        ensure!(
            (1..=1_073_741_824).contains(&limit),
            "maxMemory must be between 1 byte and 1 GiB"
        );
        ensure!(fuel <= i64::MAX as u64 && fuel > 0, "fuel must be positive");
        ensure!(ms <= 86_400_000, "timeoutMs must be between 0 and 86400000");
        ensure!(
            (1..=256).contains(&workers),
            "workers must be between 1 and 256"
        );
        ensure!(
            (1..=10_000_000).contains(&table),
            "invalid table element limit"
        );
        ensure!(
            wasi == 0 || workers == 1,
            "WASI output requires a single instance"
        );
        let args = Arc::new(argv.lines().map(str::to_owned).collect::<Vec<_>>());
        ensure!(matches!(wasi, 0 | 1 | 3), "invalid WASI flags");
        let linker = imports(&module, bindings, wasi)?;
        let mut stores = Vec::with_capacity(workers as usize);
        for _ in 0..workers {
            let limits = StoreLimitsBuilder::new()
                .memory_size(limit as usize)
                .memories(1)
                .table_elements(table as usize)
                .tables(32)
                .build();
            let mut store = Store::new(
                module.engine(),
                Host {
                    limits,
                    stdout: Vec::new(),
                    stderr: Vec::new(),
                    args: args.clone(),
                    exit: None,
                    closed: [false; 2],
                },
            );
            store.limiter(|h| &mut h.limits);
            let _timer = prepare(&mut store, fuel, ms)?;
            let instance = CALLBACK.set(callback, || linker.instantiate(&mut store, &module))?;
            stores.push(Worker {
                store,
                instance,
                fuel,
                timeout: ms,
            });
        }
        Ok(Payload::Pool(Arc::new(Pool {
            free: Mutex::new(stores),
            available: Condvar::new(),
            size: workers as usize,
        })))
    })
}

/// Modes use typed pairs (0), integers (1), doubles (2), or integer inputs and no result (3).
pub fn cw_call(
    r: &Resource,
    name: &str,
    mode: i64,
    slots: &[u64],
    callback: &Callback<'_>,
) -> Resource {
    Resource::make(|| {
        r.pool()?.with(false, |w| {
            let func = w
                .instance
                .get_func(&mut w.store, name)
                .with_context(|| format!("missing function export: {name}"))?;
            let ty = func.ty(&w.store);
            ensure!(
                slots.len() == ty.params().len() * if mode == 0 { 2 } else { 1 },
                "argument count mismatch for {name}"
            );
            // A mismatched convenience call must fail before guest code can mutate state.
            match mode {
                0 => {}
                1 => ensure!(
                    ty.results().len() == 1
                        && matches!(ty.results().next(), Some(ValType::I32 | ValType::I64)),
                    "expected one integer result from {name}"
                ),
                2 => ensure!(
                    ty.results().len() == 1
                        && matches!(ty.results().next(), Some(ValType::F32 | ValType::F64)),
                    "expected one floating-point result from {name}"
                ),
                3 => ensure!(ty.results().len() == 0, "expected a void function: {name}"),
                _ => bail!("invalid call mode"),
            }
            let mut args = Vec::with_capacity(ty.params().len());
            for (i, t) in ty.params().enumerate() {
                let tag = kind(&t);
                let bits = match mode {
                    0 => {
                        ensure!(
                            slots[i * 2] as i64 == tag,
                            "type mismatch at argument {i} of {name}"
                        );
                        slots[i * 2 + 1] as i64
                    }
                    1 | 3 => {
                        ensure!(matches!(tag, 1 | 2), "expected {t} at argument {i}");
                        slots[i] as i64
                    }
                    2 => {
                        ensure!(matches!(tag, 3 | 4), "expected {t} at argument {i}");
                        cw_bits(f64::from_bits(slots[i]), tag == 3)
                    }
                    _ => bail!("invalid call mode"),
                };
                args.push(from_raw(&t, bits)?)
            }
            let mut results = ty
                .results()
                .map(|t| from_raw(&t, 0))
                .collect::<Result<Vec<_>>>()?;
            w.store.data_mut().exit = None;
            let _timer = prepare(&mut w.store, w.fuel, w.timeout)?;
            if let Err(e) = CALLBACK.set(callback, || func.call(&mut w.store, &args, &mut results))
            {
                if w.store.data().exit.is_none() {
                    return Err(e).with_context(|| format!("calling {name}"));
                }
            }
            Ok(Payload::Values(
                results.iter().map(scalar).collect::<Result<_>>()?,
            ))
        })
    })
}
