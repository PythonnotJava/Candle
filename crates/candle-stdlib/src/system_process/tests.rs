use super::*;

#[test]
fn counter_differences_use_identity_time_and_machine_capacity() {
    let prev = Baseline {
        at: Instant::now(),
        created: 42,
        cpu: 30,
        read: 20,
        write: 60,
    };
    let next = Baseline {
        at: prev.at + std::time::Duration::from_millis(500),
        created: 42,
        cpu: 500_030,
        read: 30,
        write: 100,
    };
    assert_eq!(next.rates(None, 4), [-1; 3]);
    assert_eq!(next.rates(Some(prev), 4), [2500, 20, 80]);
    assert_eq!(prev.rates(Some(next), 4), [-1; 3]);
    assert_eq!(
        next.rates(
            Some(Baseline {
                created: 41,
                ..prev
            }),
            4
        ),
        [-1; 3]
    );
    assert_eq!(
        next.rates(Some(Baseline { read: -1, ..prev }), 4),
        [2500, -1, 80]
    );
    assert_eq!(
        next.rates(Some(Baseline { write: 200, ..prev }), 4),
        [2500, 20, -1]
    );
}

#[test]
fn invalid_requests_are_rejected_before_opening_any_process() {
    assert_eq!(process_control(-1, 0, 0, 0), INVALID);
    assert_eq!(process_control(42, 0, 0, 0), STALE);
    assert_eq!(process_control(42, 2, 9, 0), INVALID);
    assert_eq!(process_snapshot(-2, 1), "[-4,[]]");
    assert_eq!(process_snapshot(1_i64 << 32, 0), "[-4,[]]");
    assert_eq!(process_snapshot(1, -1), "[-4,[]]");
    assert_eq!(process_control(1, 1, 1, 0), PROTECTED);
}

#[cfg(any(windows, target_os = "linux"))]
#[test]
fn observes_self_without_collecting_sensitive_details_by_default() {
    let id = process_id();
    let parse = |pid, detail| {
        serde_json::from_str::<serde_json::Value>(&process_snapshot(pid, detail)).unwrap()
    };
    let first = parse(-1, 0);
    assert_eq!(first[0], 0);
    let me = first[1]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r[4][0] == id)
        .unwrap();
    assert!(!me[0].as_str().unwrap().is_empty());
    assert_eq!(me[1], "");
    assert_eq!(me[2], "");
    assert_eq!(me[3], "");
    assert!(me[4][4].as_i64().unwrap() > 0);
    assert!(me[4][9].as_i64().unwrap() > 0);
    let actual = parse(id, 1);
    assert_eq!(actual[1].as_array().unwrap().len(), 1);
    assert!(!actual[1][0][1].as_str().unwrap().is_empty());
    let created = me[4][2].as_i64().unwrap();
    assert!(created > 0);
    assert_eq!(actual[1][0][4][2], created);
    assert_eq!(process_control(id, created, 0, 0), 0);
    assert_eq!(process_control(id, created + 1, 0, 0), STALE);
    assert_eq!(process_control(id, created, 4, 32), PROTECTED);
    let next = parse(-1, 0);
    let me = next[1]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r[4][0] == id)
        .unwrap();
    assert!((0..=10_000).contains(&me[4][17].as_i64().unwrap()));
}

#[cfg(any(windows, target_os = "linux"))]
#[test]
fn controls_only_a_child_created_for_this_test() {
    use std::process::{Child, Command, Stdio};
    struct OwnedChild(Child);
    impl Drop for OwnedChild {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    #[cfg(windows)]
    let mut cmd = Command::new("cmd.exe");
    #[cfg(windows)]
    cmd.args(["/d", "/c", "set /p candle_test="]);
    #[cfg(target_os = "linux")]
    let mut cmd = Command::new("cat");
    let mut child = OwnedChild(
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let id = i64::from(child.0.id());
    let info = platform::snapshot(id, true).unwrap().pop().unwrap();
    assert_eq!(info.parent, process_id());
    let ctl = |op, value| process_control(id, info.created, op, value);
    assert_eq!(ctl(0, 0), 0);
    // A stale identity must never be able to affect the new process.
    assert_eq!(process_control(id, info.created + 1, 1, 0), STALE);
    assert!(child.0.try_wait().unwrap().is_none());
    #[cfg(windows)]
    {
        assert_eq!(ctl(4, 0), INVALID);
        assert_eq!(ctl(4, 16384), 0);
        assert_eq!(platform::snapshot(id, false).unwrap()[0].priority, 16384);
        assert_eq!(ctl(5, 0), INVALID);
        if info.affinity != 0 {
            assert_eq!(ctl(5, info.affinity), 0);
        }
    }
    assert_eq!(ctl(2, 0), 0);
    assert_eq!(ctl(3, 0), 0);
    assert_eq!(ctl(1, 42), 0);
    // Close the outstanding input pipe so pending console I/O can finish.
    drop(child.0.stdin.take());
    for _ in 0..500 {
        if child.0.try_wait().unwrap().is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let status = child.0.try_wait().unwrap().expect("the child did not exit");
    #[cfg(windows)]
    assert_eq!(status.code(), Some(42));
    #[cfg(target_os = "linux")]
    assert!(!status.success());
    assert_ne!(ctl(0, 0), 0);
}
