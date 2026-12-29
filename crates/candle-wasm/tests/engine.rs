//! Exercise the engine without the language frontend or a platform-specific linker.
use candle_wasm::*;
use std::sync::{Condvar, Mutex};
use std::time::Duration;

fn unused(_: i64, _: i64, _: i64) -> Result<i64, String> {
    Err("unexpected callback".into())
}

fn checked(result: Resource) -> Resource {
    assert_eq!(cw_error(&result), "");
    result
}

fn with_callback(workers: u64) -> Resource {
    let m = checked(cw_wat(
        r#"(module
        (import "env" "meet" (func $meet (param i64) (result i64)))
        (func (export "go") (param i64) (result i64) local.get 0 call $meet))"#,
    ));
    let pool = checked(cw_instantiate(
        &m,
        &[65536, 10000, 0, workers, 0, 32],
        "env\tmeet",
        "",
        &unused,
    ));
    cw_close(&m);
    pool
}

#[test]
fn independent_stores_execute_simultaneously_and_dispatch_to_their_own_caller() {
    let pool = with_callback(2);
    let ready = Mutex::new(0);
    let wake = Condvar::new();
    let invoke = |n: u64| {
        let result = checked(cw_call(&pool, "go", 1, &[n], &|slot, a, b| {
            assert_eq!((slot, a, b), (0, n as i64, 0));
            let mut count = ready.lock().unwrap();
            *count += 1;
            wake.notify_all();
            let (count, _) = wake
                .wait_timeout_while(count, Duration::from_secs(5), |v| *v < 2)
                .unwrap();
            if *count < 2 {
                return Err("the second store never entered".into());
            }
            Ok(a + n as i64)
        }));
        cw_value(&result, 0, false)
    };
    std::thread::scope(|scope| {
        let a = scope.spawn(|| invoke(7));
        let b = scope.spawn(|| invoke(19));
        assert_eq!(a.join().unwrap(), 14);
        assert_eq!(b.join().unwrap(), 38);
    });
}

#[test]
fn failed_and_recursive_callbacks_do_not_poison_the_store() {
    let pool = with_callback(1);
    let fail = cw_call(&pool, "go", 1, &[9], &unused);
    let result = checked(cw_call(&pool, "go", 1, &[11], &|_, a, _| {
        let nested = cw_call(&pool, "go", 1, &[8], &unused);
        assert!(cw_error(&nested).contains("recursive"));
        Ok(a)
    }));
    assert_eq!(cw_value(&result, 0, false), 11);
    assert!(cw_error(&fail).contains("unexpected callback"));
}

#[test]
fn a_bad_result_type_is_rejected_before_side_effects() {
    let m = checked(cw_wat(
        r#"(module
        (global $g (export "counter") (mut i32) (i32.const 0))
        (func (export "touch") (result i32) i32.const 1 global.set $g global.get $g))"#,
    ));
    let instance = checked(cw_instantiate(
        &m,
        &[65536, 1000, 0, 1, 0, 32],
        "",
        "",
        &unused,
    ));
    for mode in [2, 3, 4] {
        assert_ne!(
            cw_error(&cw_call(&instance, "touch", mode, &[], &unused)),
            ""
        );
    }
    assert_eq!(
        cw_value(&checked(cw_access(&instance, "counter", 2, 0, 0)), 0, false),
        0
    );
    assert_eq!(
        cw_value(
            &checked(cw_call(&instance, "touch", 1, &[], &unused)),
            0,
            false
        ),
        1
    );
}

#[test]
fn budgets_cover_both_start_and_invocation_and_allow_recovery() {
    let startup = checked(cw_wat("(module (func $start (loop br 0)) (start $start))"));
    let module = checked(cw_wat(
        r#"(module (func (export "spin") (loop br 0))
        (func (export "ok") (result i32) i32.const 42))"#,
    ));
    for (fuel, ms, reason) in [(1000, 0, "fuel"), (1000000000000, 10, "timeout")] {
        let settings = [65536, fuel, ms, 1, 0, 32];
        let error = cw_instantiate(&startup, &settings, "", "", &unused);
        assert!(cw_error(&error).contains(reason), "{}", cw_error(&error));
        let guest = checked(cw_instantiate(&module, &settings, "", "", &unused));
        let spin = cw_call(&guest, "spin", 3, &[], &unused);
        assert!(cw_error(&spin).contains(reason), "{}", cw_error(&spin));
        let result = checked(cw_call(&guest, "ok", 1, &[], &unused));
        assert_eq!(cw_value(&result, 0, false), 42);
    }
}

#[test]
fn unrelated_external_names_do_not_pull_in_the_engine() {
    assert!(is_wasm_primitive("cw_instantiate"));
    assert!(!is_wasm_primitive("cw_user_function"));
}
