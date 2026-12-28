use super::*;
use std::{
    io::BufReader,
    process::{Child, Command, Stdio},
    sync::mpsc::{self, Receiver, RecvTimeoutError},
    thread,
    time::Duration,
};

pub(super) struct Worker {
    child: Child,
    events: Receiver<Value>,
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Worker {
    fn spawn(interpreter: bool) -> io::Result<Self> {
        let marker = token();
        if marker.is_empty() {
            return Err(io::Error::other("entropy unavailable"));
        }
        let mut command = Command::new(env::current_exe()?);
        if interpreter {
            command.args(env::args_os().skip(1));
        }
        let mut child = command
            .env(CHILD_KEY, &marker)
            .env_remove("CANDLE_MCP_TOKEN")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()?;
        let mut stdout = BufReader::new(child.stdout.take().unwrap());
        let (tx, events) = mpsc::sync_channel(32);
        let worker = Self { child, events };
        thread::Builder::new()
            .name("candle-mcp-reader".into())
            .spawn(move || {
                while let Ok(Some(data)) = line(&mut stdout, 8 * MAX_BODY) {
                    let text = String::from_utf8_lossy(&data);
                    if let Some((logs, body)) = text.split_once(&marker) {
                        if !logs.is_empty() {
                            eprintln!("{logs}");
                        }
                        let Ok(value) = serde_json::from_str(body) else {
                            break;
                        };
                        if tx.send(value).is_err() {
                            break;
                        }
                    } else {
                        eprint!("{text}");
                    }
                }
            })?;
        if !worker
            .events
            .recv_timeout(Duration::from_secs(30))
            .is_ok_and(|v| v["ready"] == true)
        {
            return Err(io::Error::other("worker did not start"));
        }
        Ok(worker)
    }
}

impl Server {
    pub(super) fn execute(
        &self,
        stateful: bool,
        call: Value,
        timeout: u64,
        token: &Value,
        sink: &mut dyn protocol::Sink,
    ) -> Result<Value, String> {
        let slots = if stateful {
            &self.workers[..1]
        } else {
            &self.workers[1..]
        };
        let wait_until = Instant::now() + Duration::from_millis(timeout);
        let mut slot = loop {
            if let Some(slot) = slots.iter().find_map(|slot| slot.try_lock().ok()) {
                break slot;
            }
            if Instant::now() >= wait_until || sink.cancelled() {
                return Err("Server busy: tool not started".into());
            }
            thread::sleep(Duration::from_millis(5));
        };
        if sink.cancelled() {
            return Err("Cancelled".into());
        }
        if slot.is_none() {
            *slot = Some(
                Worker::spawn(self.interpreter)
                    .map_err(|e| format!("Cannot start tool worker: {e}"))?,
            );
        }
        let worker = slot.as_mut().unwrap();
        let deadline = Instant::now() + Duration::from_millis(timeout);
        if writeln!(worker.child.stdin.as_mut().unwrap(), "{call}").is_err() {
            *slot = None;
            return Err("Tool worker stopped, recreate any handles".into());
        }
        let mut last = -1.0;
        let reason = loop {
            if sink.cancelled() {
                break "Tool cancelled";
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break "Tool timed out";
            }
            match worker
                .events
                .recv_timeout(remaining.min(Duration::from_millis(40)))
            {
                Ok(event) => {
                    if let Some(progress) = event["progress"].as_f64() {
                        if !token.is_null() && progress > last {
                            last = progress;
                            let mut params = event;
                            params["progressToken"] = token.clone();
                            sink.event(&json!({"jsonrpc":"2.0","method":"notifications/progress","params":params}));
                        }
                    } else if let Some(error) = event["error"].as_str() {
                        return Err(error.to_owned());
                    } else if let Some(value) = event.get("value") {
                        return Ok(value.clone());
                    } else {
                        break "Invalid tool response";
                    }
                }
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => break "Tool worker stopped",
            }
        };
        *slot = None;
        if stateful {
            Err(format!("{reason}, worker reset. Recreate any handles."))
        } else {
            Err(reason.into())
        }
    }
}
