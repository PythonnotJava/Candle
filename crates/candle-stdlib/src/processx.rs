//! Child processes, cancel tokens and timers — the pieces an agent needs to run
//! a tool and to stop a run.

use std::collections::HashMap;
use std::process::{Child, Command, Stdio};
use std::sync::{
    Arc, Condvar, LazyLock, Mutex, RwLock,
    atomic::{AtomicI64, Ordering},
};

// Both handle types may be created in one section and used in another.
// Keep IDs unique across the whole process, including worker pool restarts.
static NEXT_HANDLE: AtomicI64 = AtomicI64::new(1);
type ChildHandle = Arc<Mutex<Child>>;
static PROCESSES: LazyLock<Mutex<HashMap<i64, ChildHandle>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static CANCELS: LazyLock<RwLock<HashMap<i64, Arc<CancelToken>>>> =
    LazyLock::new(|| RwLock::new(HashMap::new()));

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum CancelState {
    #[default]
    Pending,
    Cancelled,
    Released,
}

#[derive(Default)]
struct CancelToken {
    state: Mutex<CancelState>,
    changed: Condvar,
}

impl CancelToken {
    fn cancelled(&self) -> bool {
        *self.state.lock().unwrap() == CancelState::Cancelled
    }

    fn finish(&self, result: CancelState) {
        let mut state = self.state.lock().unwrap();
        if *state == CancelState::Pending {
            *state = result;
            self.changed.notify_all();
        }
    }
}

fn cancellation(token: i64) -> Option<Arc<CancelToken>> {
    if token <= 0 {
        return None;
    }
    CANCELS.read().unwrap().get(&token).cloned()
}

#[derive(Clone, Debug, Default)]
pub struct ExecResult {
    pub status: i64,
    pub stdout: String,
    pub stderr: String,
    pub timed_out: bool,
    pub error: Option<String>,
}

/// Runs a command to completion.
///
/// `args` are passed as separate argv entries (no shell); `cwd` may be empty.
/// `timeout_ms` < 0 means no timeout. When the timeout fires the process is
/// killed and `timed_out` is set.
pub fn exec(
    program: &str,
    args: &[String],
    cwd: &str,
    env: &[(String, String)],
    timeout_ms: i64,
) -> ExecResult {
    exec_ex(program, args, cwd, env, timeout_ms, 0)
}

/// Same as `exec` but honours a cancel token (`token > 0`): the child is
/// killed when the token is signalled, and the result reports `timed_out`
/// (callers treat "killed" the same way).
pub fn exec_ex(
    program: &str,
    args: &[String],
    cwd: &str,
    env: &[(String, String)],
    timeout_ms: i64,
    token: i64,
) -> ExecResult {
    // Hold only this token, never the registry lock, while the child runs.
    let cancellation = cancellation(token);
    if cancellation.as_ref().is_some_and(|flag| flag.cancelled()) {
        return ExecResult {
            status: -1,
            timed_out: true,
            ..Default::default()
        };
    }
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if !cwd.is_empty() {
        command.current_dir(cwd);
    }
    for (name, value) in env {
        command.env(name, value);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => {
            return ExecResult {
                status: -1,
                error: Some(error.to_string()),
                ..Default::default()
            };
        }
    };

    let stdout_handle = drain(child.stdout.take());
    let stderr_handle = drain(child.stderr.take());

    let deadline = if timeout_ms >= 0 {
        Some(std::time::Instant::now() + std::time::Duration::from_millis(timeout_ms as u64))
    } else {
        None
    };

    let mut timed_out = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.code().unwrap_or(-1) as i64,
            Ok(None) => {}
            Err(_) => break -1,
        }
        if deadline.is_some_and(|end| std::time::Instant::now() >= end)
            || cancellation.as_ref().is_some_and(|flag| flag.cancelled())
        {
            if child.kill().is_ok() {
                let _ = child.wait();
            }
            timed_out = true;
            break -1;
        }
        std::thread::sleep(std::time::Duration::from_millis(4));
    };

    ExecResult {
        status,
        stdout: stdout_handle.join().unwrap_or_default(),
        stderr: stderr_handle.join().unwrap_or_default(),
        timed_out,
        error: None,
    }
}

fn drain<R: std::io::Read + Send + 'static>(source: Option<R>) -> std::thread::JoinHandle<String> {
    std::thread::spawn(move || {
        let Some(mut source) = source else {
            return String::new();
        };
        let mut bytes = Vec::new();
        let _ = source.read_to_end(&mut bytes);
        String::from_utf8_lossy(&bytes).into_owned()
    })
}

/// Starts a command without waiting. Returns a handle (> 0) or 0.
pub fn spawn(program: &str, args: &[String], cwd: &str) -> i64 {
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if !cwd.is_empty() {
        command.current_dir(cwd);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        command.creation_flags(0x0800_0000);
    }
    let Ok(child) = command.spawn() else {
        return 0;
    };
    let handle = NEXT_HANDLE.fetch_add(1, Ordering::Relaxed);
    PROCESSES
        .lock()
        .unwrap()
        .insert(handle, Arc::new(Mutex::new(child)));
    handle
}

/// 1 when still running, 0 when finished, -1 for an unknown handle.
pub fn running(handle: i64) -> i64 {
    let Some(child) = PROCESSES.lock().unwrap().get(&handle).cloned() else {
        return -1;
    };
    let state = match child.lock().unwrap().try_wait() {
        Ok(Some(_)) => 0,
        Ok(None) => 1,
        Err(_) => -1,
    };
    if state == 0 {
        PROCESSES.lock().unwrap().remove(&handle);
    }
    state
}

pub fn kill(handle: i64) -> bool {
    let Some(child) = PROCESSES.lock().unwrap().remove(&handle) else {
        return false;
    };
    let mut child = child.lock().unwrap();
    if child.kill().is_err() {
        return false;
    }
    let _ = child.wait();
    true
}

// ------------------------------------------------------------- cancel tokens

pub fn cancel_new() -> i64 {
    let token = NEXT_HANDLE.fetch_add(1, Ordering::Relaxed);
    CANCELS
        .write()
        .unwrap()
        .insert(token, Arc::new(CancelToken::default()));
    token
}

pub fn cancel_flag(token: i64) -> bool {
    cancellation(token).is_some_and(|flag| flag.cancelled())
}

pub fn cancel_signal(token: i64) {
    if let Some(flag) = cancellation(token) {
        flag.finish(CancelState::Cancelled);
    }
}

pub fn cancel_release(token: i64) {
    let removed = CANCELS.write().unwrap().remove(&token);
    if let Some(flag) = removed {
        flag.finish(CancelState::Released);
    }
}

/// Wait for a signal without polling or locking unrelated tokens.
/// Returns 1 when cancelled, 0 on timeout or release.
pub fn cancel_wait(token: i64, timeout_ms: i64) -> i64 {
    let Some(flag) = cancellation(token) else {
        return 0;
    };
    let timeout = std::time::Duration::from_millis(timeout_ms.max(0) as u64);
    let (state, _) = flag
        .changed
        .wait_timeout_while(flag.state.lock().unwrap(), timeout, |state| {
            *state == CancelState::Pending
        })
        .unwrap();
    i64::from(*state == CancelState::Cancelled)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_a_command_and_captures_output() {
        #[cfg(windows)]
        let result = exec("cmd", &["/c".into(), "echo hi".into()], "", &[], -1);
        #[cfg(not(windows))]
        let result = exec("sh", &["-c".into(), "echo hi".into()], "", &[], -1);
        assert!(result.stdout.contains("hi"));
        assert_eq!(result.status, 0);
    }

    #[test]
    fn cancel_flags_start_false() {
        let token = cancel_new();
        assert!(!cancel_flag(token));
        cancel_signal(token);
        assert!(cancel_flag(token));
        cancel_release(token);
        assert!(!cancel_flag(token));
    }

    #[test]
    fn tokens_are_unique_across_workers_and_survive_creator_exit() {
        let creators: Vec<_> = (0..8).map(|_| std::thread::spawn(cancel_new)).collect();
        let tokens: Vec<_> = creators.into_iter().map(|t| t.join().unwrap()).collect();
        assert_eq!(
            tokens
                .iter()
                .collect::<std::collections::HashSet<_>>()
                .len(),
            8
        );
        let first = tokens[0];
        std::thread::spawn(move || cancel_signal(first))
            .join()
            .unwrap();
        assert_eq!(cancel_wait(first, 0), 1);
        for &token in &tokens[1..] {
            assert_eq!(cancel_wait(token, 0), 0);
        }
        for token in tokens {
            cancel_release(token);
        }
    }

    #[test]
    fn cancellation_reaches_all_waiters_without_holding_the_registry() {
        let token = cancel_new();
        let barrier = Arc::new(std::sync::Barrier::new(5));
        let workers: Vec<_> = (0..4)
            .map(|_| {
                let ready = barrier.clone();
                std::thread::spawn(move || {
                    ready.wait();
                    cancel_wait(token, 2_000)
                })
            })
            .collect();
        barrier.wait();
        let other = cancel_new();
        cancel_signal(token);
        for worker in workers {
            assert_eq!(worker.join().unwrap(), 1);
        }
        assert!(!cancel_flag(other));
        cancel_release(other);
        cancel_release(token);
        assert_eq!(cancel_wait(token, 0), 0);
    }

    #[test]
    fn a_different_worker_can_stop_a_running_child() {
        // Reuse the test binary as a portable blocking child. Its marker is
        // created only after spawn, so the test cannot pass via pre-cancel.
        const MARKER: &str = "CANDLE_PROCESSX_TEST_READY_PATH";
        if let Some(path) = std::env::var_os(MARKER) {
            std::fs::write(path, b"ready").unwrap();
            std::thread::sleep(std::time::Duration::from_secs(5));
            return;
        }
        let token = cancel_new();
        let file = std::env::temp_dir().join(format!(
            "candle-processx-ready-{}-{token}",
            std::process::id()
        ));
        let env = [(MARKER.to_owned(), file.to_string_lossy().into_owned())];
        let exe = std::env::current_exe().unwrap();
        let worker = std::thread::spawn(move || {
            exec_ex(
                exe.to_str().unwrap(),
                &["a_different_worker_can_stop_a_running_child".into()],
                "",
                &env,
                -1,
                token,
            )
        });
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while !file.exists() && !worker.is_finished() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let ready = file.exists();
        cancel_signal(token);
        let result = worker.join().unwrap();
        cancel_release(token);
        let _ = std::fs::remove_file(file);
        assert!(ready, "child failed to start: {result:?}");
        assert!(result.timed_out && result.status == -1, "{result:?}");
    }

    #[test]
    fn pre_cancelled_exec_does_not_start_the_child() {
        let token = cancel_new();
        std::thread::spawn(move || cancel_signal(token))
            .join()
            .unwrap();
        let result = exec_ex("not-a-real-candle-program", &[], "", &[], -1, token);
        assert_eq!(result.status, -1);
        assert!(result.timed_out && result.error.is_none());
        cancel_release(token);
    }
}
