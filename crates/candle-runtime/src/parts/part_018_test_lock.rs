#[cfg(test)]
mod tests {
    use super::*;

    fn test_lock() -> std::sync::MutexGuard<'static, ()> {
        static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    unsafe fn string(text: &str) -> *mut CandleObject {
        unsafe { candle_rt_string_from_utf8(text.as_ptr(), text.len()) }
    }

    unsafe extern "C" fn reduction_value(index: i64) -> i64 {
        index + 1
    }

    #[test]
    #[cfg(target_pointer_width = "64")]
    fn managed_object_size_stays_within_64_bytes() {
        assert!(std::mem::size_of::<CandleObject>() <= 64,
            "CandleObject {} bytes, payload {}, string {}",
            std::mem::size_of::<CandleObject>(),
            std::mem::size_of::<ObjectPayload>(),
            std::mem::size_of::<ManagedString>());
    }

    #[test]
    fn small_slots_preserve_bounds_and_trace_last_reference() {
        let _guard = test_lock();
        candle_rt_gc_shutdown();
        for fields in [1, 3, 4, 5, 64] {
            let last = fields - 1;
            let mut instance = candle_rt_object_new(1000, fields, 1 << last);
            unsafe { candle_rt_gc_add_root(&mut instance) };
            let child = heap_string("child".into());
            unsafe {
                candle_rt_object_set_ref(instance, last, child);
                candle_rt_object_set_i64(instance, fields, 42);
                assert_eq!(candle_rt_object_get_i64(instance, fields), 0);
            }
            assert_eq!(candle_rt_gc_collect(), 0);
            assert_eq!(unsafe { candle_rt_object_get_ref(instance, last) }, child);
            unsafe { candle_rt_gc_remove_root(&mut instance) };
            assert_eq!(candle_rt_gc_collect(), 2);
        }
    }

    #[test]
    fn exception_message_survives_stress_during_construction() {
        let _guard = test_lock();
        candle_rt_gc_shutdown();
        candle_rt_gc_set_stress(true);
        set_typed_exception(TYPE_RANGE_ERROR, "invalid range");
        candle_rt_gc_collect();
        assert_eq!(candle_rt_gc_live_objects(), 2);
        let exception = candle_rt_exception_take();
        let message = unsafe { candle_rt_object_get_ref(exception, 0) };
        assert_eq!(string_bytes(message), Some(&b"invalid range"[..]));
        candle_rt_gc_set_stress(false);
        candle_rt_gc_shutdown();
    }

    #[test]
    fn publishing_wakes_all_consumers_before_producer_returns() {
        use super::parallel_signals::{candle_rt_parallel_signal, run};
        struct Probe {
            count: AtomicUsize,
            early: AtomicBool,
        }
        unsafe extern "C" fn producer(env: *mut CandleObject) {
            let probe = unsafe { &*env.cast::<Probe>() };
            candle_rt_parallel_signal(0);
            candle_rt_parallel_signal(0);
            let deadline = Instant::now() + Duration::from_secs(3);
            blocking_io(|| {
                while probe.count.load(Ordering::Acquire) < 2 && Instant::now() < deadline {
                    std::thread::sleep(Duration::from_millis(1));
                }
            });
            probe.early.store(probe.count.load(Ordering::Acquire) == 2, Ordering::Release);
        }
        unsafe extern "C" fn consumer(env: *mut CandleObject) {
            let probe = unsafe { &*env.cast::<Probe>() };
            probe.count.fetch_add(1, Ordering::AcqRel);
        }
        let _guard = test_lock();
        let probe = Probe { count: AtomicUsize::new(0), early: AtomicBool::new(false) };
        let env = std::ptr::from_ref(&probe) as usize;
        let tasks = [
            (producer as *const () as usize, env),
            (consumer as *const () as usize, env),
            (consumer as *const () as usize, env),
        ];
        assert!(run(&tasks, &[1, 2], 3));
        assert!(probe.early.load(Ordering::Acquire));
        assert_eq!(probe.count.load(Ordering::Acquire), 2);
    }

    #[test]
    fn parallel_for_uses_worker_local_integer_reduction() {
        let _guard = test_lock();
        let total =
            parallel_for_reduce_add_with_workers(reduction_value as *const () as usize, 0, 100, 4);
        assert_eq!(total, Some(5050));
        assert_eq!(
            parallel_for_reduce_add_with_workers(reduction_value as *const () as usize, 5, 5, 4,),
            Some(0)
        );
    }

    unsafe extern "C" fn identity(index: i64) -> i64 {
        index
    }

    #[test]
    fn parallel_reductions_handle_range_edges_and_wrapping() {
        let _guard = test_lock();
        let task = identity as *const () as usize;
        let end = i64::MAX;
        let start = end - 7;
        assert_eq!(parallel_range_len(i64::MIN, end), usize::MAX);
        let combine: [fn(i64, i64) -> i64; 4] =
            [i64::wrapping_add, i64::wrapping_mul, i64::min, i64::max];
        for (op, neutral) in [0, 1, i64::MAX, i64::MIN].into_iter().enumerate() {
            for (lo, hi) in [(start, end), (i64::MIN, i64::MIN + 9), (end, i64::MIN)] {
                let expected = (lo..hi).fold(neutral, combine[op]);
                for workers in [1, 4] {
                    assert_eq!(
                        parallel_for_reduce_with_workers(task, lo, hi, workers, op as i64),
                        Some(expected)
                    );
                }
            }
        }
    }

    #[test]
    fn repeated_teams_reuse_threads_and_skip_unnecessary_collection() {
        let _guard = test_lock();
        candle_rt_gc_shutdown();
        let team = || run_parallel_team(2, |_, _| std::thread::current().id()).unwrap();
        let initial = team();
        assert_ne!(initial[0], initial[1]);
        assert_eq!(initial, team());
        assert_eq!(candle_rt_gc_collection_count(), 0);
    }

    #[test]
    fn nested_workers_join_and_keep_outer_roots_alive_under_stress() {
        let _guard = test_lock();
        candle_rt_gc_shutdown();
        candle_rt_gc_set_stress(true);
        for _ in 0..8 {
            let values = run_parallel_team(2, |_, _| {
                let mut live = unsafe { string("outer root") };
                unsafe { candle_rt_gc_add_root(&mut live) };
                let tasks = [(allocate_during_parallel_region as *const () as usize, 0); 3];
                assert!(parallel_run_with_workers(&tasks, 2));
                let kind = candle_rt_object_type(live);
                unsafe { candle_rt_gc_remove_root(&mut live) };
                kind
            });
            assert_eq!(values, Some(vec![TYPE_STRING, TYPE_STRING]));
        }
        assert_eq!(candle_rt_gc_live_objects(), 0);
        assert_eq!(candle_rt_gc_root_count(), 0);
        candle_rt_gc_shutdown();
    }

    #[test]
    fn parses_and_corrects_parallel_worker_configuration() {
        assert_eq!(
            parse_parallel_max_workers(r#"{"parallel":{"max_workers":0}}"#),
            Ok(Some(0))
        );
        assert_eq!(
            parse_parallel_max_workers(r#"{"parallel":{"max_workers":4}}"#),
            Ok(Some(4))
        );
        assert_eq!(parse_parallel_max_workers(r#"{"other":true}"#), Ok(None));
        assert!(parse_parallel_max_workers(r#"{"parallel":{"max_workers":"all"}}"#).is_err());
        assert_eq!(correct_parallel_workers(None, 8), Ok(8));
        assert_eq!(correct_parallel_workers(Some(0), 8), Ok(8));
        assert_eq!(correct_parallel_workers(Some(3), 8), Ok(3));
        assert_eq!(correct_parallel_workers(Some(99), 8), Ok(8));
        assert_eq!(correct_parallel_workers(Some(1), 0), Ok(1));
        assert!(correct_parallel_workers(Some(-1), 8).is_err());
    }

    #[test]
    fn loads_parallel_worker_limit_from_config_file() {
        let _guard = test_lock();
        static NEXT_CONFIG_ID: std::sync::atomic::AtomicUsize =
            std::sync::atomic::AtomicUsize::new(0);
        let id = NEXT_CONFIG_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "candle-parallel-config-{}-{}.json",
            std::process::id(),
            id
        ));
        struct ConfigEnvGuard {
            previous: Option<std::ffi::OsString>,
            path: std::path::PathBuf,
        }
        impl Drop for ConfigEnvGuard {
            fn drop(&mut self) {
                let _ = std::fs::remove_file(&self.path);
                // SAFETY: this guard is dropped while the runtime-wide test lock is held.
                unsafe {
                    if let Some(value) = self.previous.take() {
                        std::env::set_var("CANDLE_CONFIG", value);
                    } else {
                        std::env::remove_var("CANDLE_CONFIG");
                    }
                }
            }
        }
        let guard = ConfigEnvGuard {
            previous: std::env::var_os("CANDLE_CONFIG"),
            path: path.clone(),
        };
        // SAFETY: this test holds the runtime-wide test lock while changing the process environment.
        unsafe { std::env::set_var("CANDLE_CONFIG", &path) };
        let available = std::thread::available_parallelism()
            .map(usize::from)
            .unwrap_or(1)
            .max(1);
        std::fs::write(&path, r#"{"parallel":{"max_workers":0}}"#)
            .expect("write all-worker parallel config");
        assert_eq!(parallel_worker_limit(), available);
        std::fs::write(&path, r#"{"parallel":{"max_workers":1}}"#)
            .expect("write single-worker parallel config");
        assert_eq!(parallel_worker_limit(), 1);
        std::fs::write(&path, r#"{"parallel":{"max_workers":999999}}"#)
            .expect("write oversized parallel config");
        assert_eq!(parallel_worker_limit(), available);
        drop(guard);
    }

    static PARALLEL_ACTIVE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    static PARALLEL_PEAK: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

    unsafe extern "C" fn allocate_during_parallel_region(_: *mut CandleObject) {
        for _ in 0..32 {
            let _ = unsafe { string("parallel allocation") };
        }
    }

    #[test]
    fn parallel_region_defers_gc_until_all_workers_join() {
        let _guard = test_lock();
        candle_rt_gc_shutdown();
        candle_rt_gc_set_stress(true);
        // `(code pointer, environment)` — these test tasks ignore the env.
        let tasks = vec![(allocate_during_parallel_region as *const () as usize, 0usize); 4];
        assert!(parallel_run_with_workers(&tasks, 4));
        assert!(!parallel_region_active());
        assert_eq!(candle_rt_gc_live_objects(), 0);
        assert!(candle_rt_gc_collection_count() >= 1);
        candle_rt_gc_shutdown();
    }

    unsafe extern "C" fn observe_parallel_overlap(_: *mut CandleObject) {
        let active = PARALLEL_ACTIVE.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
        PARALLEL_PEAK.fetch_max(active, std::sync::atomic::Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(20));
        PARALLEL_ACTIVE.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }

    #[test]
    fn parallel_worker_team_respects_limit_and_overlaps_tasks() {
        let _guard = test_lock();
        let tasks = vec![(observe_parallel_overlap as *const () as usize, 0usize); 4];
        PARALLEL_ACTIVE.store(0, std::sync::atomic::Ordering::SeqCst);
        PARALLEL_PEAK.store(0, std::sync::atomic::Ordering::SeqCst);
        assert!(parallel_run_with_workers(&tasks, 1));
        assert_eq!(PARALLEL_PEAK.load(std::sync::atomic::Ordering::SeqCst), 1);

        PARALLEL_ACTIVE.store(0, std::sync::atomic::Ordering::SeqCst);
        PARALLEL_PEAK.store(0, std::sync::atomic::Ordering::SeqCst);
        assert!(parallel_run_with_workers(&tasks, 2));
        assert!(PARALLEL_PEAK.load(std::sync::atomic::Ordering::SeqCst) >= 2);
    }

    static PARALLEL_FOR_VISITS: std::sync::OnceLock<Vec<std::sync::atomic::AtomicUsize>> =
        std::sync::OnceLock::new();
    static PARALLEL_FOR_THREADS: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashSet<std::thread::ThreadId>>,
    > = std::sync::OnceLock::new();

    unsafe extern "C" fn observe_parallel_for(index: i64) {
        let visits = PARALLEL_FOR_VISITS.get_or_init(|| {
            (0..16)
                .map(|_| std::sync::atomic::AtomicUsize::new(0))
                .collect()
        });
        visits[index as usize].fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        PARALLEL_FOR_THREADS
            .get_or_init(|| std::sync::Mutex::new(std::collections::HashSet::new()))
            .lock()
            .expect("parallel-for thread set poisoned")
            .insert(std::thread::current().id());
        std::thread::sleep(Duration::from_millis(2));
    }

    #[test]
    fn parallel_for_distributes_each_iteration_once() {
        let _guard = test_lock();
        let visits = PARALLEL_FOR_VISITS.get_or_init(|| {
            (0..16)
                .map(|_| std::sync::atomic::AtomicUsize::new(0))
                .collect()
        });
        for visit in visits {
            visit.store(0, std::sync::atomic::Ordering::SeqCst);
        }
        PARALLEL_FOR_THREADS
            .get_or_init(|| std::sync::Mutex::new(std::collections::HashSet::new()))
            .lock()
            .expect("parallel-for thread set poisoned")
            .clear();
        assert!(parallel_for_with_workers(
            observe_parallel_for as *const () as usize,
            0,
            16,
            4
        ));
        assert!(
            visits
                .iter()
                .all(|visit| visit.load(std::sync::atomic::Ordering::SeqCst) == 1)
        );
        let threads = PARALLEL_FOR_THREADS
            .get()
            .expect("parallel-for thread set initialized")
            .lock()
            .expect("parallel-for thread set poisoned")
            .len();
        assert!(threads >= 2);
    }

    unsafe extern "C" fn noop_resume(_: *mut CandleObject) {}
    unsafe extern "C" fn noop_generator_resume(_: *mut CandleObject) -> bool {
        false
    }
    unsafe extern "C" fn noop_generator_close(_: *mut CandleObject) -> bool {
        true
    }

    #[test]
    fn terminal_async_and_generator_states_release_frame_references() {
        let _guard = test_lock();
        candle_rt_gc_shutdown();

        let mut future = candle_rt_async_future_new(200, noop_resume, 1, 1);
        let future_child = unsafe { string("future frame") };
        candle_rt_async_set_slot(future, 0, future_child as usize as u64);
        unsafe { candle_rt_gc_add_root(&mut future) };
        assert!(candle_rt_future_complete(future, 0, false));
        assert_eq!(candle_rt_gc_collect(), 1);
        assert_eq!(candle_rt_gc_live_objects(), 1);
        unsafe { candle_rt_gc_remove_root(&mut future) };

        let mut generator =
            candle_rt_generator_new(201, noop_generator_resume, noop_generator_close, 1, 1);
        let generator_child = unsafe { string("generator frame") };
        candle_rt_generator_set_slot(generator, 0, generator_child as usize as u64);
        unsafe { candle_rt_gc_add_root(&mut generator) };
        candle_rt_generator_complete(generator);
        assert_eq!(candle_rt_gc_collect(), 2);
        assert_eq!(candle_rt_gc_live_objects(), 1);
        unsafe { candle_rt_gc_remove_root(&mut generator) };
        candle_rt_gc_shutdown();
    }

    /// Regression: a worker thread that touches the exception API registers its
    /// `thread_local` slot as a GC root. When the thread ends, the TLS block is
    /// released — so the root address dangles and the next `collect()` reads
    /// freed memory (observed as an access violation 0xC0000005 in
    /// `examples/parallel_gc_stress.candle`, ~50% of runs).
    ///
    /// `PendingExceptionSlot::drop` now unregisters it.
    #[test]
    fn a_dead_worker_thread_does_not_leave_a_dangling_gc_root() {
        let _guard = test_lock();
        candle_rt_gc_shutdown();
        let before = candle_rt_gc_root_count();
        let worker = std::thread::spawn(|| {
            candle_rt_exception_set(std::ptr::null_mut());
            assert!(candle_rt_gc_root_count() > 0, "worker should register its slot");
        });
        worker.join().expect("worker thread");
        assert_eq!(
            candle_rt_gc_root_count(),
            before,
            "the finished thread's TLS root must be unregistered"
        );
        // Collecting now must not read the freed TLS block.
        let _ = candle_rt_gc_collect();
        candle_rt_gc_shutdown();
    }

    #[test]
    fn gc_shutdown_clears_timers_exceptions_roots_and_heap() {
        let _guard = test_lock();
        candle_rt_gc_shutdown();
        let mut rooted = unsafe { string("rooted") };
        unsafe { candle_rt_gc_add_root(&mut rooted) };
        let timer = candle_rt_future_delayed(200, 60_000_000);
        let error = unsafe { string("pending") };
        candle_rt_exception_set(error);
        assert!(!timer.is_null());
        assert!(candle_rt_gc_live_objects() >= 3);
        assert!(candle_rt_gc_allocation_count() >= 3);
        candle_rt_gc_shutdown();
        assert_eq!(candle_rt_gc_live_objects(), 0);
        assert_eq!(candle_rt_gc_allocation_count(), 0);
        assert_eq!(candle_rt_gc_collection_count(), 0);
        assert!(!candle_rt_exception_has());
        let scheduler = scheduler().lock().expect("scheduler lock poisoned");
        assert!(scheduler.ready.is_empty());
        assert!(scheduler.timers.is_empty());
        assert_eq!(scheduler.next_timer_sequence, 0);
    }

    #[test]
    fn pending_exception_is_rooted_after_runtime_restart() {
        let _guard = test_lock();
        candle_rt_gc_shutdown();
        let error = unsafe { string("restart") };
        candle_rt_exception_set(error);
        candle_rt_gc_collect();
        let caught = candle_rt_exception_take();
        assert_eq!(candle_rt_object_type(caught), TYPE_STRING);
        candle_rt_gc_shutdown();
    }

    unsafe extern "C" fn throw_in_worker(_: *mut CandleObject) {
        candle_rt_exception_set(unsafe { string("worker failure") });
    }

    #[test]
    fn worker_exception_survives_collection_between_throw_and_join() {
        let _guard = test_lock();
        candle_rt_gc_shutdown();
        candle_rt_gc_set_stress(true);
        for workers in [1, 2, 2] {
            let tasks = [(throw_in_worker as *const () as usize, 0); 2];
            assert!(parallel_run_with_workers(&tasks, workers));
            let caught = candle_rt_exception_take();
            assert_eq!(candle_rt_object_type(caught), TYPE_STRING);
            assert_eq!(managed_string_bytes(caught).as_deref(), Some(&b"worker failure"[..]));
            assert_eq!(candle_rt_gc_collect(), 1);
            assert_eq!(candle_rt_gc_root_count(), 0);
        }
        candle_rt_gc_shutdown();
    }

    #[test]
    fn repeated_allocation_and_collection_returns_to_baseline() {
        let _guard = test_lock();
        candle_rt_gc_shutdown();
        for _ in 0..20 {
            for index in 0..500 {
                let _ = unsafe { string(&format!("temporary-{index}")) };
            }
            candle_rt_gc_collect();
            assert_eq!(candle_rt_gc_live_objects(), 0);
        }
        assert_eq!(candle_rt_gc_live_objects(), 0);
        candle_rt_gc_shutdown();
    }

    #[test]
    fn rooted_strings_survive_collection() {
        let _guard = test_lock();
        candle_rt_gc_shutdown();
        let mut value = unsafe { string("Candle") };
        unsafe { candle_rt_gc_add_root(&mut value) };
        assert_eq!(candle_rt_gc_collect(), 0);
        assert_eq!(candle_rt_gc_live_objects(), 1);
        unsafe { candle_rt_gc_remove_root(&mut value) };
        assert_eq!(candle_rt_gc_collect(), 1);
        assert_eq!(candle_rt_gc_live_objects(), 0);
    }

    #[test]
    fn compares_string_contents_across_allocations() {
        let _guard = test_lock();
        candle_rt_gc_shutdown();
        let mut left = unsafe { string("bootstrap") };
        let mut right = unsafe { string("bootstrap") };
        let mut other = unsafe { string("lexer") };
        unsafe {
            candle_rt_gc_add_root(&mut left);
            candle_rt_gc_add_root(&mut right);
            candle_rt_gc_add_root(&mut other);
        }
        assert!(candle_rt_string_equal(left, right));
        assert!(!candle_rt_string_equal(left, other));
        assert!(candle_rt_string_equal(
            std::ptr::null_mut(),
            std::ptr::null_mut()
        ));
        assert!(!candle_rt_string_equal(left, std::ptr::null_mut()));
        unsafe {
            candle_rt_gc_remove_root(&mut other);
            candle_rt_gc_remove_root(&mut right);
            candle_rt_gc_remove_root(&mut left);
        }
        candle_rt_gc_shutdown();
    }

    #[test]
    fn concatenates_utf8_strings() {
        let _guard = test_lock();
        candle_rt_gc_shutdown();
        let mut left = unsafe { string("烛") };
        let mut right = unsafe { string("光") };
        unsafe {
            candle_rt_gc_add_root(&mut left);
            candle_rt_gc_add_root(&mut right);
        }
        let mut result = unsafe { candle_rt_string_concat(left, right) };
        unsafe { candle_rt_gc_add_root(&mut result) };
        assert_eq!(candle_rt_object_type(result), TYPE_STRING);
        assert_eq!(candle_rt_gc_collect(), 0);
        unsafe {
            candle_rt_gc_remove_root(&mut result);
            candle_rt_gc_remove_root(&mut right);
            candle_rt_gc_remove_root(&mut left);
        }
        assert_eq!(candle_rt_gc_collect(), 3);
    }

    #[test]
    fn traces_reference_fields_in_instances() {
        let _guard = test_lock();
        candle_rt_gc_shutdown();
        let child = unsafe { string("child") };
        let mut parent = candle_rt_object_new(100, 1, 1);
        unsafe {
            candle_rt_object_set_ref(parent, 0, child);
            candle_rt_gc_add_root(&mut parent);
        }
        let _ = child;
        assert_eq!(candle_rt_gc_collect(), 0);
        assert_eq!(candle_rt_gc_live_objects(), 2);
        unsafe { candle_rt_gc_remove_root(&mut parent) };
        assert_eq!(candle_rt_gc_collect(), 2);
    }

    #[test]
    fn field_cache_thread_visibility_and_sweep() {
        let _guard = test_lock();
        candle_rt_gc_shutdown();
        let mut object = candle_rt_object_new(1000, 16, 0);
        unsafe { candle_rt_gc_add_root(&mut object) };
        let addr = object as usize;
        std::thread::scope(|scope| {
            for i in 0..16 {
                scope.spawn(move || {
                    for v in 0..1000 {
                        set_instance_field(addr as *mut CandleObject, i, v + i as u64);
                    }
                });
            }
        });
        for i in 0..16 {
            assert_eq!(instance_field(object, i), Some(999 + i as u64));
        }
        candle_rt_gc_shutdown();
        assert_eq!(instance_field(object, 0), None);
        assert_eq!(instance_field(std::ptr::dangling_mut(), 0), None);
    }

    #[test]
    fn large_list_growth_requests_collection_only_at_allocation() {
        let _guard = test_lock();
        candle_rt_gc_shutdown();
        let mut object = candle_rt_list_new(1000, false);
        unsafe { candle_rt_gc_add_root(&mut object) };
        LIST_GROWTH.store(LIST_GC_THRESHOLD - 4096, Ordering::Relaxed);
        for i in 0..512 { candle_rt_list_add(object, i); }
        assert_eq!(candle_rt_gc_collection_count(), 0);
        candle_rt_list_new(1000, false);
        assert_eq!(candle_rt_gc_collection_count(), 1);
        assert_eq!(LIST_GROWTH.load(Ordering::Relaxed), 0);
        assert_eq!(candle_rt_list_get(object, 511), 511);
        unsafe { candle_rt_gc_remove_root(&mut object) };
        candle_rt_gc_shutdown();
    }

    #[test]
    #[cfg(target_pointer_width = "64")]
    fn list_header_v1_matches_generated_loads_after_every_mutation() {
        let mut object = CandleObject {
            type_id: 1000,
            marked: false,
            payload: ObjectPayload::List {
                elements: vec![42].into(),
                elements_are_references: false,
            },
        };
        let check = |obj: &CandleObject| {
            let ObjectPayload::List { elements, .. } = &obj.payload else { unreachable!() };
            let start = std::ptr::from_ref(obj).cast::<u8>();
            // Check offsets before reading to avoid ever reading padding.
            assert_eq!(std::ptr::from_ref(&elements.len).cast::<u8>(), start.wrapping_add(16));
            assert_eq!(std::ptr::from_ref(&elements.base).cast::<u8>(), start.wrapping_add(24));
            // SAFETY: repr(u8) stores the discriminant at the start of the payload.
            assert_eq!(unsafe { start.add(8).read() }, 6);
            assert_eq!(elements.len, elements.items.len());
            assert_eq!(elements.base.cast_const(), elements.items.as_ptr());
        };
        check(&object);
        for i in 0..20_000 {
            let ObjectPayload::List { elements, .. } = &mut object.payload else { unreachable!() };
            elements.push(i);
            check(&object);
        }
        let ObjectPayload::List { elements, .. } = &mut object.payload else { unreachable!() };
        elements.extend_from_slice(&vec![8; 50_000]);
        check(&object);
        let ObjectPayload::List { elements, .. } = &mut object.payload else { unreachable!() };
        elements.remove(10);
        check(&object);
    }

    #[test]
    fn list_storage_survives_growth_removal_and_disjoint_writes() {
        let _guard = test_lock();
        candle_rt_gc_shutdown();
        let list = candle_rt_list_new(1000, false);
        for i in 0..4097 { candle_rt_list_add(list, i); }
        assert!(candle_rt_list_remove(list, 0));
        let addr = list as usize;
        std::thread::scope(|scope| {
            for lane in 0..4 {
                scope.spawn(move || {
                    for i in (lane..4096).step_by(4) {
                        let base = unsafe { candle_rt_list_data_mut(addr as *mut CandleObject) };
                        unsafe { base.add(i).write(2 * i as u64) };
                    }
                });
            }
        });
        for i in 0..4096 {
            assert_eq!(candle_rt_list_get(list, i), 2 * i as u64);
        }
        candle_rt_gc_shutdown();
    }

    unsafe extern "C" fn record_context(context: *mut CandleObject) {
        let ObjectPayload::Instance { fields, .. } = &mut unsafe { &mut *context }.payload else {
            return;
        };
        fields[0].fetch_add(1, Ordering::AcqRel);
    }

    #[test]
    fn future_completes_only_once_and_preserves_value() {
        let _guard = test_lock();
        candle_rt_gc_shutdown();
        let future = candle_rt_future_new(200);
        assert_eq!(candle_rt_future_state(future), FutureState::Pending as i64);
        assert!(candle_rt_future_complete(future, 42, false));
        assert!(!candle_rt_future_complete(future, 99, false));
        assert!(!candle_rt_future_fail(future, ptr::null_mut()));
        assert_eq!(
            candle_rt_future_state(future),
            FutureState::Completed as i64
        );
        assert_eq!(candle_rt_future_value(future), 42);
        candle_rt_gc_shutdown();
    }

    #[test]
    fn future_schedules_continuations_in_fifo_order() {
        let _guard = test_lock();
        candle_rt_gc_shutdown();
        let future = candle_rt_future_new(200);
        let first = candle_rt_object_new(201, 1, 0);
        let second = candle_rt_object_new(201, 1, 0);
        assert!(candle_rt_future_then(future, record_context, first));
        assert!(candle_rt_future_then(future, record_context, second));
        assert_eq!(candle_rt_scheduler_pending(), 0);
        assert!(candle_rt_future_complete(future, 0, false));
        assert_eq!(candle_rt_scheduler_pending(), 2);
        assert!(candle_rt_scheduler_run_one());
        assert_eq!(unsafe { candle_rt_object_get_i64(first, 0) }, 1);
        assert_eq!(unsafe { candle_rt_object_get_i64(second, 0) }, 0);
        assert_eq!(candle_rt_scheduler_run(), 1);
        assert_eq!(unsafe { candle_rt_object_get_i64(second, 0) }, 1);
        candle_rt_gc_shutdown();
    }

    #[test]
    fn completed_future_schedules_new_continuation() {
        let _guard = test_lock();
        candle_rt_gc_shutdown();
        let future = candle_rt_future_new(200);
        let context = candle_rt_object_new(201, 1, 0);
        assert!(candle_rt_future_complete(future, 7, false));
        assert!(candle_rt_future_then(future, record_context, context));
        assert_eq!(candle_rt_scheduler_run(), 1);
        assert_eq!(unsafe { candle_rt_object_get_i64(context, 0) }, 1);
        candle_rt_gc_shutdown();
    }

    #[test]
    fn failed_future_keeps_error_alive() {
        let _guard = test_lock();
        candle_rt_gc_shutdown();
        let mut future = candle_rt_future_new(200);
        let error = unsafe { string("boom") };
        unsafe { candle_rt_gc_add_root(&mut future) };
        assert!(candle_rt_future_fail(future, error));
        assert_eq!(candle_rt_future_state(future), FutureState::Failed as i64);
        assert_eq!(candle_rt_gc_collect(), 0);
        assert_eq!(candle_rt_future_error(future), error);
        unsafe { candle_rt_gc_remove_root(&mut future) };
        assert_eq!(candle_rt_gc_collect(), 2);
    }

    unsafe extern "C" fn complete_async(context: *mut CandleObject) {
        let value = candle_rt_async_get_slot(context, 0);
        assert!(candle_rt_future_complete(context, value + 1, false));
    }

    unsafe extern "C" fn stream_test_resume(stream: *mut CandleObject) {
        let state = candle_rt_stream_resume_state(stream);
        if state == 0 {
            candle_rt_stream_yield(stream, 42, false, 1);
        } else {
            candle_rt_stream_complete(stream);
        }
    }

    unsafe extern "C" fn stream_test_close(_: *mut CandleObject) {}

    #[test]
    fn stream_requests_values_lazily_and_completes() {
        let _guard = test_lock();
        candle_rt_gc_shutdown();
        let stream = candle_rt_stream_new(41, stream_test_resume, stream_test_close, 0, 0);
        let first = candle_rt_stream_request_next(stream, 40);
        assert_eq!(candle_rt_future_state(first), FutureState::Pending as i64);
        assert!(candle_rt_scheduler_run() > 0);
        assert_eq!(candle_rt_future_state(first), FutureState::Completed as i64);
        assert_eq!(candle_rt_future_value(first), 1);
        assert_eq!(candle_rt_stream_current(stream), 42);

        let second = candle_rt_stream_request_next(stream, 40);
        assert!(candle_rt_scheduler_run() > 0);
        assert_eq!(
            candle_rt_future_state(second),
            FutureState::Completed as i64
        );
        assert_eq!(candle_rt_future_value(second), 0);
        assert_eq!(
            candle_rt_stream_state(stream),
            StreamState::Completed as i64
        );
        candle_rt_gc_shutdown();
    }

    unsafe extern "C" fn stream_fail_resume(stream: *mut CandleObject) {
        let error = unsafe { string("stream failed") };
        candle_rt_stream_fail(stream, error);
    }

    #[test]
    fn stream_failure_releases_frame_slots_but_keeps_error_alive() {
        let _guard = test_lock();
        candle_rt_gc_shutdown();
        let mut stream = candle_rt_stream_new(41, stream_fail_resume, stream_test_close, 1, 1);
        let child = unsafe { string("slot") };
        candle_rt_stream_set_slot(stream, 0, child as usize as u64);
        unsafe { candle_rt_gc_add_root(&mut stream) };
        let request = candle_rt_stream_request_next(stream, 40);
        assert!(candle_rt_scheduler_run() > 0);
        assert_eq!(candle_rt_future_state(request), FutureState::Failed as i64);
        assert_eq!(candle_rt_stream_state(stream), StreamState::Failed as i64);
        let failure = candle_rt_future_error(request);
        assert!(!failure.is_null());
        // The request Future is not rooted here, so collection reclaims it and
        // the obsolete frame slot value. The rooted failed Stream still keeps
        // the failure object alive.
        assert_eq!(candle_rt_gc_collect(), 2);
        assert_eq!(candle_rt_object_type(failure), TYPE_STRING);
        unsafe { candle_rt_gc_remove_root(&mut stream) };
        assert!(candle_rt_gc_collect() >= 2);
    }

    #[test]
    fn http_get_reads_body_from_local_server() {
        let _guard = test_lock();
        candle_rt_gc_shutdown();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            let mut request = [0u8; 1024];
            let count = socket.read(&mut request).unwrap();
            assert!(String::from_utf8_lossy(&request[..count]).starts_with("GET /hello HTTP/1.1"));
            socket
                .write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Length: 6\r\nConnection: close\r\n\r\nCandle",
                )
                .unwrap();
        });
        let url = unsafe { string(&format!("http://{address}/hello")) };
        let response = candle_rt_http_get_response(url);
        assert!(!response.is_null());
        assert_eq!(candle_rt_http_response_status(response), 200);
        let body = candle_rt_http_response_body(response);
        assert_eq!(managed_string_bytes(body).unwrap(), b"Candle");
        let header_name = unsafe { string("content-length") };
        let header = candle_rt_http_response_header(response, header_name);
        assert_eq!(managed_string_bytes(header).unwrap(), b"6");
        server.join().unwrap();
        candle_rt_gc_shutdown();
    }

    #[test]
    fn http_post_sends_body_and_parses_response() {
        let _guard = test_lock();
        candle_rt_gc_shutdown();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            let mut request = [0u8; 4096];
            let count = socket.read(&mut request).unwrap();
            let text = String::from_utf8_lossy(&request[..count]);
            assert!(text.starts_with("POST /submit HTTP/1.1"));
            assert!(text.contains("Content-Type: application/json"));
            assert!(text.ends_with("{\"ok\":true}"));
            socket
                .write_all(b"HTTP/1.1 201 Created\r\nContent-Type: text/plain\r\nContent-Length: 7\r\nConnection: close\r\n\r\ncreated")
                .unwrap();
        });
        let url = unsafe { string(&format!("http://{address}/submit")) };
        let body = unsafe { string("{\"ok\":true}") };
        let content_type = unsafe { string("application/json") };
        let response = candle_rt_http_post_response(url, body, content_type);
        assert_eq!(candle_rt_http_response_status(response), 201);
        assert_eq!(
            managed_string_bytes(candle_rt_http_response_body(response)).unwrap(),
            b"created"
        );
        server.join().unwrap();
        candle_rt_gc_shutdown();
    }

    #[test]
    fn stream_cancel_is_idempotent() {
        let _guard = test_lock();
        candle_rt_gc_shutdown();
        let stream = candle_rt_stream_new(41, stream_test_resume, stream_test_close, 0, 0);
        assert!(candle_rt_stream_cancel(stream));
        assert!(!candle_rt_stream_cancel(stream));
        assert_eq!(
            candle_rt_stream_state(stream),
            StreamState::Cancelled as i64
        );
        candle_rt_gc_shutdown();
    }

    #[test]
    fn future_delayed_completes_after_deadline_and_survives_gc() {
        let _guard = test_lock();
        candle_rt_gc_shutdown();
        let future = candle_rt_future_delayed(200, 5_000);
        assert_eq!(candle_rt_future_state(future), FutureState::Pending as i64);
        assert_eq!(candle_rt_gc_collect(), 0);
        let started = Instant::now();
        candle_rt_scheduler_run();
        assert!(started.elapsed() >= Duration::from_millis(4));
        assert_eq!(
            candle_rt_future_state(future),
            FutureState::Completed as i64
        );
        candle_rt_gc_shutdown();
    }

    #[test]
    fn async_frame_keeps_references_beyond_the_inline_mask() {
        let _guard = test_lock();
        candle_rt_gc_shutdown();
        let mut future = candle_rt_async_future_new(200, complete_async, 66, 0);
        unsafe { candle_rt_gc_add_root(&mut future) };
        let child = candle_rt_object_new(201, 0, 0);
        candle_rt_async_set_slot(future, 64, child as usize as u64);
        candle_rt_async_set_slot(future, 65, u64::MAX);
        assert_eq!(candle_rt_gc_collect(), 0);
        candle_rt_async_set_slot(future, 64, 0);
        assert_eq!(candle_rt_gc_collect(), 1);
        unsafe { candle_rt_gc_remove_root(&mut future) };
        assert_eq!(candle_rt_gc_collect(), 1);
    }

    #[test]
    fn async_frame_is_scheduled_and_keeps_slots() {
        let _guard = test_lock();
        candle_rt_gc_shutdown();
        let future = candle_rt_async_future_new(200, complete_async, 1, 0);
        candle_rt_async_set_slot(future, 0, 41);
        assert!(candle_rt_async_schedule(future));
        assert_eq!(candle_rt_scheduler_run(), 1);
        assert_eq!(candle_rt_future_value(future), 42);
        candle_rt_gc_shutdown();
    }

    unsafe extern "C" fn resume_after_await(context: *mut CandleObject) {
        let awaited = candle_rt_async_awaited(context);
        assert!(candle_rt_future_complete(
            context,
            candle_rt_future_value(awaited) + 1,
            false,
        ));
    }

    #[test]
    fn async_suspend_resumes_when_awaited_future_completes() {
        let _guard = test_lock();
        candle_rt_gc_shutdown();
        let owner = candle_rt_async_future_new(200, resume_after_await, 0, 0);
        let awaited = candle_rt_future_new(200);
        assert!(candle_rt_async_suspend(owner, awaited, 7));
        assert_eq!(candle_rt_async_state(owner), 7);
        assert_eq!(candle_rt_scheduler_pending(), 0);
        assert!(candle_rt_future_complete(awaited, 41, false));
        assert_eq!(candle_rt_scheduler_run(), 1);
        assert_eq!(candle_rt_future_value(owner), 42);
        candle_rt_gc_shutdown();
    }

    #[test]
    fn scheduled_context_is_a_gc_root() {
        let _guard = test_lock();
        candle_rt_gc_shutdown();
        let mut future = candle_rt_future_new(200);
        let context = candle_rt_object_new(201, 1, 0);
        unsafe { candle_rt_gc_add_root(&mut future) };
        assert!(candle_rt_future_complete(future, 0, false));
        assert!(candle_rt_future_then(future, record_context, context));
        assert_eq!(candle_rt_gc_collect(), 0);
        assert_eq!(candle_rt_scheduler_run(), 1);
        unsafe { candle_rt_gc_remove_root(&mut future) };
        assert_eq!(candle_rt_gc_collect(), 2);
    }

    #[test]
    fn safepoint_collects_mid_parallel_region_under_stress() {
        let _guard = test_lock();
        candle_rt_gc_shutdown();
        candle_rt_gc_set_stress(true);
        // With stress mode, every allocation in the parallel region requests a
        // safepoint. Workers should cooperatively collect between iterations
        // rather than deferring everything to the post-join collection.
        let tasks = vec![(allocate_during_parallel_region as *const () as usize, 0usize); 4];
        assert!(parallel_run_with_workers(&tasks, 4));
        // After join, the final collection in ParallelRegionGuard::drop fires.
        // If safepoints worked, mid-region collections also happened.
        let collections = candle_rt_gc_collection_count();
        // At minimum: 1 mid-parallel safepoint + 1 post-join = 2 collections.
        assert!(
            collections >= 2,
            "expected at least 2 collections (safepoint + join), got {collections}"
        );
        assert_eq!(candle_rt_gc_live_objects(), 0);
        candle_rt_gc_shutdown();
    }

    #[test]
    fn atomic_int_basic_operations() {
        let _guard = test_lock();
        candle_rt_gc_shutdown();
        let atom = candle_rt_atomic_int_new(42);
        assert!(!atom.is_null());
        assert_eq!(candle_rt_atomic_int_load(atom), 42);

        candle_rt_atomic_int_store(atom, 100);
        assert_eq!(candle_rt_atomic_int_load(atom), 100);

        let prev = candle_rt_atomic_int_add(atom, 10);
        assert_eq!(prev, 100);
        assert_eq!(candle_rt_atomic_int_load(atom), 110);

        assert!(candle_rt_atomic_int_compare_and_swap(atom, 110, 999));
        assert_eq!(candle_rt_atomic_int_load(atom), 999);
        assert!(!candle_rt_atomic_int_compare_and_swap(atom, 0, 1));
        assert_eq!(candle_rt_atomic_int_load(atom), 999);

        candle_rt_gc_shutdown();
    }

    #[test]
    fn atomic_int_survives_gc_when_rooted() {
        let _guard = test_lock();
        candle_rt_gc_shutdown();
        let mut atom = candle_rt_atomic_int_new(7);
        unsafe { candle_rt_gc_add_root(&mut atom) };
        candle_rt_atomic_int_add(atom, 3);
        assert_eq!(candle_rt_gc_collect(), 0);
        assert_eq!(candle_rt_atomic_int_load(atom), 10);
        unsafe { candle_rt_gc_remove_root(&mut atom) };
        assert_eq!(candle_rt_gc_collect(), 1);
        candle_rt_gc_shutdown();
    }

    #[test]
    fn frame_cleanup_handles_nested_calls_and_interleaved_single_roots() {
        let _guard = test_lock();
        candle_rt_gc_shutdown();
        let count = candle_rt_gc_root_count();
        let mut outer = [ptr::null_mut(); 8];
        let mut inner = [ptr::null_mut(); 5];
        let mut single = ptr::null_mut();
        unsafe {
            candle_rt_gc_add_frame(outer.as_mut_ptr(), outer.len());
            outer[7] = string("outer");
            candle_rt_gc_add_frame(inner.as_mut_ptr(), inner.len());
            inner[0] = string("inner");
            candle_rt_gc_add_root(&mut single);
            single = string("single");
            assert_eq!(candle_rt_gc_root_count(), count + 14);
            assert_eq!(candle_rt_gc_collect(), 0);
            assert_eq!(string_bytes(inner[0]).unwrap(), b"inner");
            candle_rt_gc_remove_frame(inner.as_mut_ptr(), inner.len());
            assert_eq!(candle_rt_gc_collect(), 1);
            assert_eq!(string_bytes(outer[7]).unwrap(), b"outer");
            assert_eq!(string_bytes(single).unwrap(), b"single");
            candle_rt_gc_remove_root(&mut single);
            candle_rt_gc_remove_frame(outer.as_mut_ptr(), outer.len());
            assert_eq!(candle_rt_gc_root_count(), count);
            assert_eq!(candle_rt_gc_collect(), 2);
        }
        candle_rt_gc_shutdown();
    }

    #[test]
    fn worker_stack_roots_survive_gc_and_nested_teams_then_retire() {
        let _guard = test_lock();
        candle_rt_gc_shutdown();
        candle_rt_gc_set_stress(true);
        let before = candle_rt_gc_root_count();
        for _ in 0..3 {
            let completed = run_parallel_team(4, |id, _| {
                let mut slot = heap_string(format!("worker-{id}"));
                unsafe { candle_rt_gc_add_root(&mut slot) };
                let mut frame = [ptr::null_mut(); 3];
                unsafe { candle_rt_gc_add_frame(frame.as_mut_ptr(), frame.len()) };
                frame[1] = heap_string("framed".into());
                // Nested inline jobs cannot unregister the parent's slots.
                run_parallel_team(1, |_, _| {
                    let mut inner = heap_string("inner".into());
                    unsafe { candle_rt_gc_add_root(&mut inner) };
                    candle_rt_gc_collect();
                    safepoint_barrier_poll();
                    assert_eq!(string_bytes(inner).unwrap(), b"inner");
                    unsafe { candle_rt_gc_remove_root(&mut inner) };
                }).unwrap();
                assert_eq!(string_bytes(slot).unwrap(), format!("worker-{id}").as_bytes());
                assert_eq!(string_bytes(frame[1]).unwrap(), b"framed");
                unsafe { candle_rt_gc_remove_frame(frame.as_mut_ptr(), frame.len()) };
                unsafe { candle_rt_gc_remove_root(&mut slot) };
                set_typed_exception(TYPE_RANGE_ERROR, "temporary");
                assert!(!candle_rt_exception_take().is_null());
            });
            assert_eq!(completed.unwrap().len(), 4);
            assert_eq!(candle_rt_gc_root_count(), before);
            assert!(heap().lock().unwrap().worker_roots.is_empty());
        }
        candle_rt_gc_shutdown();
    }

    #[test]
    fn atomic_int_concurrent_add() {
        let _guard = test_lock();
        candle_rt_gc_shutdown();
        let atom = candle_rt_atomic_int_new(0);
        // Simulate concurrent access: pass pointer as usize (as LLVM codegen does)
        let atom_addr = atom as usize;
        std::thread::scope(|scope| {
            let mut handles = Vec::new();
            for _ in 0..4 {
                handles.push(scope.spawn(move || {
                    let ptr = atom_addr as *mut CandleObject;
                    for _ in 0..1000 {
                        candle_rt_atomic_int_add(ptr, 1);
                    }
                }));
            }
            for handle in handles {
                handle.join().unwrap();
            }
        });
        assert_eq!(candle_rt_atomic_int_load(atom), 4000);
        candle_rt_gc_shutdown();
    }

    #[test]
    fn string_lists_keep_intermediate_elements_alive_under_gc_stress() {
        let _guard = test_lock();
        candle_rt_gc_shutdown();
        candle_rt_gc_set_stress(true);
        let items: Vec<_> = (0..128).map(|i| format!("item-{i}")).collect();
        let list = std_list(items.clone(), 4242);
        assert_eq!(list_of_strings(list), items);
        candle_rt_gc_set_stress(false);
        candle_rt_gc_shutdown();
    }

    #[test]
    fn reference_collection_rejects_non_pointer_words_without_dereferencing_them() {
        let _guard = test_lock();
        candle_rt_gc_shutdown();
        let item = heap_string("a".into()) as u64;
        let words = [2, u64::MAX, item];
        assert_eq!(collection_position(words.into_iter(), 3, true), None);
        assert_eq!(collection_position(words.into_iter(), item, true), Some(2));
        candle_rt_gc_shutdown();
    }

    #[test]
    fn string_membership_and_removal_use_value_equality() {
        let _guard = test_lock();
        candle_rt_gc_shutdown();
        let list = std_list(vec!["same".into()], 4242);
        let set = candle_rt_set_new(4243, true);
        let first = heap_string("same".into()) as u64;
        let second = heap_string("same".into()) as u64;
        assert!(candle_rt_list_contains(list, first));
        assert!(candle_rt_list_remove(list, second));
        assert!(candle_rt_set_add(set, first));
        assert!(!candle_rt_set_add(set, second));
        assert!(candle_rt_set_contains(set, second));
        assert!(candle_rt_set_remove(set, second));
        assert_eq!(candle_rt_set_length(set), 0);
        candle_rt_gc_shutdown();
    }
}
