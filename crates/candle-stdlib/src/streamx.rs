//! SSE / streaming-HTTP reader shared by both backends.
//!
//! A background thread runs `curl -N` (the system binary) and pushes complete
//! lines into a queue; callers poll. `stop()` kills the child so a cancelled
//! agent run does not leak a process.

use std::collections::HashMap;
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

struct StreamHandle {
    queue: Mutex<VecDeque<String>>,
    /// Raw chunks (used by `poll_bytes` — the caller wants everything, not
    /// just complete lines: progress bars and JSON deltas without a newline).
    chunks: Mutex<VecDeque<String>>,
    done: AtomicBool,
    cancelled: AtomicBool,
    status: Mutex<String>,
    /// Optional `CancelToken` handle (`0` = none). The reader thread checks it
    /// alongside its own `cancelled` flag, so pressing "stop" in the UI kills
    /// the curl child even when the caller never reaches `stop(handle)`.
    token: i64,
}

static STREAMS: std::sync::OnceLock<Mutex<HashMap<i64, Arc<StreamHandle>>>> =
    std::sync::OnceLock::new();
static NEXT_ID: std::sync::OnceLock<Mutex<i64>> = std::sync::OnceLock::new();

fn streams() -> &'static Mutex<HashMap<i64, Arc<StreamHandle>>> {
    STREAMS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn next_id() -> i64 {
    let lock = NEXT_ID.get_or_init(|| Mutex::new(1));
    let mut guard = lock.lock().unwrap();
    let id = *guard;
    *guard += 1;
    id
}

fn curl_binary() -> String {
    std::env::var("CANDLE_CURL").unwrap_or_else(|_| "curl.exe".to_string())
}

/// Starts a streaming request. `method` is `"POST"` or `"GET"`.
pub fn start(url: &str, method: &str, body: &str, headers: &str) -> i64 {
    start_with_token(url, method, body, headers, 0)
}

/// Like `start`, but a signalled `CancelToken` (`token > 0`) also stops the
/// stream: the reader thread kills the curl child and marks the handle done.
pub fn start_with_token(url: &str, method: &str, body: &str, headers: &str, token: i64) -> i64 {
    let handle = next_id();
    let state = Arc::new(StreamHandle {
        queue: Mutex::new(VecDeque::new()),
        chunks: Mutex::new(VecDeque::new()),
        done: AtomicBool::new(false),
        cancelled: AtomicBool::new(false),
        status: Mutex::new(String::new()),
        token,
    });
    streams().lock().unwrap().insert(handle, Arc::clone(&state));

    let url = url.to_string();
    let method = method.to_uppercase();
    let body = body.to_string();
    let headers = headers.to_string();

    std::thread::spawn(move || {
        let mut command = std::process::Command::new(curl_binary());
        command
            .arg("-s")
            .arg("-N")
            .arg("--no-buffer")
            .arg("-X")
            .arg(&method)
            .arg("--max-redirs")
            .arg("0");
        for header in headers
            .lines()
            .map(|line| line.trim())
            .filter(|line| !line.is_empty())
        {
            command.arg("-H").arg(header);
        }
        if method != "GET" && !body.is_empty() {
            // Send the body from a file so quotes, newlines and non-ASCII survive.
            let temp = std::env::temp_dir().join(format!("candle-stream-{handle}.json"));
            if std::fs::write(&temp, &body).is_ok() {
                command.arg("--data-binary").arg(format!("@{}", temp.display()));
            } else {
                command.arg("--data-binary").arg(&body);
            }
        }
        command.arg(&url);
        command.stdout(std::process::Stdio::piped());
        command.stderr(std::process::Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt as _;
            command.creation_flags(0x0800_0000);
        }
        let Ok(mut child) = command.spawn() else {
            *state.status.lock().unwrap() = "curl spawn failed".into();
            state.done.store(true, Ordering::Relaxed);
            return;
        };
        let stderr = child.stderr.take();
        let err_state = Arc::clone(&state);
        let stderr_thread = std::thread::spawn(move || {
            use std::io::Read as _;
            let Some(mut source) = stderr else {
                return;
            };
            let mut bytes = Vec::new();
            let _ = source.read_to_end(&mut bytes);
            *err_state.status.lock().unwrap() = String::from_utf8_lossy(&bytes).into_owned();
        });
        if let Some(stdout) = child.stdout.take() {
            let mut pending: Vec<u8> = Vec::new();
            let mut chunk = [0u8; 4096];
            use std::io::Read as _;
            let mut reader = stdout;
            loop {
                if state.cancelled.load(Ordering::Relaxed)
                    || (state.token > 0 && crate::processx::cancel_flag(state.token))
                {
                    let _ = child.kill();
                    break;
                }
                match reader.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(count) => {
                        pending.extend_from_slice(&chunk[..count]);
                        state
                            .chunks
                            .lock()
                            .unwrap()
                            .push_back(String::from_utf8_lossy(&chunk[..count]).into_owned());
                        while let Some(position) = pending.iter().position(|byte| *byte == b'\n') {
                            let line: Vec<u8> = pending.drain(..=position).collect();
                            let text = String::from_utf8_lossy(&line[..line.len() - 1])
                                .trim_end_matches('\r')
                                .to_string();
                            state.queue.lock().unwrap().push_back(text);
                        }
                    }
                    Err(_) => break,
                }
            }
            if !pending.is_empty() {
                let text = String::from_utf8_lossy(&pending).trim().to_string();
                if !text.is_empty() {
                    state.queue.lock().unwrap().push_back(text);
                }
            }
        }
        let _ = child.wait();
        let _ = stderr_thread.join();
        state.done.store(true, Ordering::Relaxed);
    });
    handle
}

pub fn poll(handle: i64) -> String {
    let Some(state) = streams().lock().unwrap().get(&handle).cloned() else {
        return String::new();
    };
    state.queue.lock().unwrap().pop_front().unwrap_or_default()
}

/// Pops one raw chunk (not line-oriented): whatever the socket delivered.
///
/// Use this when the response is a single stream without newlines (progress
/// bars, binary-ish payloads). `poll` stays for SSE where lines matter.
pub fn poll_chunk(handle: i64) -> String {
    let Some(state) = streams().lock().unwrap().get(&handle).cloned() else {
        return String::new();
    };
    state
        .chunks
        .lock()
        .unwrap()
        .pop_front()
        .unwrap_or_default()
}

/// Raw chunks waiting (as opposed to `pending` which counts lines).
pub fn pending_chunks(handle: i64) -> i64 {
    let Some(state) = streams().lock().unwrap().get(&handle).cloned() else {
        return 0;
    };
    state.chunks.lock().unwrap().len() as i64
}

pub fn pending(handle: i64) -> i64 {
    let Some(state) = streams().lock().unwrap().get(&handle).cloned() else {
        return 0;
    };
    state.queue.lock().unwrap().len() as i64
}

pub fn done(handle: i64) -> bool {
    let Some(state) = streams().lock().unwrap().get(&handle).cloned() else {
        return true;
    };
    state.done.load(Ordering::Relaxed)
}

pub fn stop(handle: i64) {
    if let Some(state) = streams().lock().unwrap().get(&handle).cloned() {
        state.cancelled.store(true, Ordering::Relaxed);
    }
    streams().lock().unwrap().remove(&handle);
}

pub fn status(handle: i64) -> String {
    let Some(state) = streams().lock().unwrap().get(&handle).cloned() else {
        return String::new();
    };
    state.status.lock().unwrap().clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_signalled_cancel_token_stops_the_stream() {
        // A cancel token that is already signalled must prevent the reader
        // from blocking on the child.
        let token = crate::processx::cancel_new();
        crate::processx::cancel_signal(token);
        let handle = start_with_token(
            "http://10.255.255.1/",
            "GET",
            "",
            "",
            token,
        );
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !done(handle) && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(done(handle), "stream should finish once the token is signalled");
        stop(handle);
        crate::processx::cancel_release(token);
    }

    #[test]
    fn unknown_handles_are_finished_and_empty() {
        assert!(done(999_999));
        assert_eq!(poll(999_999), "");
        assert_eq!(pending(999_999), 0);
    }
}
