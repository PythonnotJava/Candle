impl WorkerGuard {
    fn enter() -> Self {
        *RUNNING_WORKERS.lock().unwrap() += 1;
        Self(IN_WORKER.replace(true))
    }
}

impl Drop for WorkerGuard {
    fn drop(&mut self) {
        IN_WORKER.set(self.0);
        let mut running = RUNNING_WORKERS.lock().unwrap();
        if !self.0 {
            // A nested inline job shares its calling worker's root stack.
            if let Some(stack) = WORKER_ROOTS.with(|slot| slot.take()) {
                let mut heap = heap().lock().unwrap();
                heap.worker_roots.retain(|entry| !Arc::ptr_eq(entry, &stack));
            }
        }
        *running -= 1;
        collect_if_parked(&running);
    }
}
