//! MCP 2026-07-28 tools server. The host owns transport and deadlines. A
//! persistent child executes typed Candle calls without sharing protocol I/O.
mod http;
mod protocol;
mod worker;

use serde_json::{Value, json};
use std::{
    env,
    io::{self, BufRead, Write},
    sync::{Mutex, OnceLock},
    time::Instant,
};
use worker::Worker;

const VERSION: &str = "2026-07-28";
const MAX_BODY: usize = 1024 * 1024;
const CHILD_KEY: &str = "CANDLE_INTERNAL_MCP_PIPE";
static MARKER: OnceLock<String> = OnceLock::new();

struct Server {
    manifest: Value,
    interpreter: bool,
    // Slot zero holds all typed handles. Stateless calls only use slots 1..,
    // so timing out an unrelated tool never destroys a client's models.
    workers: [Mutex<Option<Worker>>; 5],
    timeout: u64,
}

pub fn now() -> i64 {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    EPOCH.get_or_init(Instant::now).elapsed().as_millis() as i64
}

pub fn token() -> String {
    use std::fmt::Write;
    let mut bytes = [0u8; 24];
    if getrandom::getrandom(&mut bytes).is_err() {
        return String::new();
    }
    let mut key = String::with_capacity(48);
    for b in bytes {
        let _ = write!(key, "{b:02x}");
    }
    key
}

// A private frame marker separates worker replies from arbitrary tool prints.
// The parent forwards unframed output to stderr, never to a client's stdout.
fn frame(message: Value) {
    if let Some(marker) = MARKER.get() {
        let mut out = io::stdout().lock();
        let _ = writeln!(out, "{marker}{message}");
        let _ = out.flush();
    }
}

pub fn next_call() -> String {
    if MARKER.get().is_none() {
        return String::new();
    }
    let mut s = String::new();
    if io::stdin().read_line(&mut s).is_err() {
        return String::new();
    }
    s
}

pub fn reply(value: &str, failed: bool) {
    if failed {
        frame(json!({"error":value}));
        return;
    }
    match serde_json::from_str::<Value>(value) {
        Ok(data) => frame(json!({"value":data})),
        Err(_) => frame(json!({"error":"Tool produced a non-JSON result (NaN or infinity)"})),
    }
}

pub fn progress(value: f64, total: f64, message: &str) {
    if value.is_finite() && total.is_finite() && value >= 0. && value <= total {
        frame(json!({"progress":value,"total":total,"message":message}));
    }
}

pub fn start(manifest: &str, args: Vec<String>, interpreter: bool) -> i64 {
    if let Ok(marker) = env::var(CHILD_KEY) {
        if marker.len() != 48
            || !marker.bytes().all(|b| b.is_ascii_hexdigit())
            || MARKER.set(marker).is_err()
        {
            return 1;
        }
        frame(json!({"ready":true}));
        return -1;
    }
    match serve(manifest, args, interpreter) {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("Candle MCP: {error}");
            1
        }
    }
}

fn serve(manifest: &str, args: Vec<String>, interpreter: bool) -> Result<(), String> {
    let mut transport = "stdio";
    let mut host = "127.0.0.1";
    let mut port = 8080u16;
    let mut timeout = 30000;
    let mut args = args.iter().skip(1);
    let mut http_opts = false;
    while let Some(flag) = args.next() {
        let val = args
            .next()
            .ok_or_else(|| format!("missing value for {flag}"))?;
        match flag.as_str() {
            "--transport" => transport = val,
            "--host" => {
                host = val;
                http_opts = true;
            }
            "--port" => {
                port = val.parse().map_err(|_| "invalid port")?;
                http_opts = true;
            }
            "--timeout" => {
                timeout = val
                    .parse()
                    .ok()
                    .filter(|v| (1..=86400000).contains(v))
                    .ok_or("invalid timeout in ms")?
            }
            _ => return Err(format!("unknown server option {flag}")),
        }
    }
    let server = Server {
        manifest: serde_json::from_str(manifest).map_err(|e| e.to_string())?,
        interpreter,
        workers: Default::default(),
        timeout,
    };
    match transport {
        "stdio" if !http_opts => protocol::stdio(server),
        "stdio" => Err("--host and --port require --transport http".into()),
        "http" => http::serve(server, host, port),
        _ => Err("supported transports are stdio and http".into()),
    }
}

fn line(reader: &mut impl BufRead, max: usize) -> io::Result<Option<Vec<u8>>> {
    use std::io::Read;
    let mut buf = Vec::new();
    let n = reader.take(max as u64 + 1).read_until(b'\n', &mut buf)?;
    if n > max {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "frame too large",
        ));
    }
    Ok((n != 0).then_some(buf))
}
