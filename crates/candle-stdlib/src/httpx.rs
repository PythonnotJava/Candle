//! One-shot HTTP with custom headers.
//!
//! The old runtime path (`perform_http_request`) only carried a Content-Type,
//! so `Authorization: Bearer ...` was impossible. This is the replacement: the
//! caller supplies `\n`-separated `Name: Value` lines and gets status, headers
//! and body back.

use std::process::Command;

#[derive(Clone, Debug, Default)]
pub struct Response {
    pub status: i64,
    pub headers: Vec<(String, String)>,
    pub body: String,
    pub error: Option<String>,
}

impl Response {
    /// Header lookup (case-insensitive); empty when absent.
    pub fn header(&self, name: &str) -> &str {
        let needle = name.to_ascii_lowercase();
        self.headers
            .iter()
            .find(|(key, _)| key.to_ascii_lowercase() == needle)
            .map(|(_, value)| value.as_str())
            .unwrap_or("")
    }

    pub fn ok(&self) -> bool {
        self.error.is_none()
    }
}

fn curl_binary() -> String {
    std::env::var("CANDLE_CURL").unwrap_or_else(|_| "curl.exe".to_string())
}

/// Default timeout (ms) when the caller does not pass one: 60 s, overridable
/// through `CANDLE_HTTP_TIMEOUT`.
///
/// Without this a hung connection blocked the whole agent loop forever.
fn default_timeout_ms() -> i64 {
    std::env::var("CANDLE_HTTP_TIMEOUT")
        .ok()
        .and_then(|value| value.trim().parse::<i64>().ok())
        .filter(|value| *value > 0)
        .unwrap_or(60_000)
}

fn run(method: &str, url: &str, body: Option<&str>, headers: &str, timeout_ms: i64) -> Response {
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return Response {
            error: Some("HTTP URL must use http:// or https://".into()),
            ..Default::default()
        };
    }
    let timeout_ms = if timeout_ms > 0 {
        timeout_ms
    } else {
        default_timeout_ms()
    };
    let mut command = Command::new(curl_binary());
    command.args([
        "-s",
        "-S",
        "-i",
        "--max-redirs",
        "0",
        "--max-time",
        &format!("{:.3}", timeout_ms as f64 / 1000.0),
        "-X",
        method,
    ]);
    for line in headers.lines().map(str::trim).filter(|line| !line.is_empty()) {
        command.arg("-H").arg(line);
    }
    if let Some(body) = body {
        if !body.is_empty() {
            let temp = std::env::temp_dir().join(format!(
                "candle-http-{}.bin",
                std::process::id()
            ));
            if std::fs::write(&temp, body).is_ok() {
                command.arg("--data-binary").arg(format!("@{}", temp.display()));
            } else {
                command.arg("--data-binary").arg(body);
            }
        }
    }
    command.arg(url);
    command.stdout(std::process::Stdio::piped());
    command.stderr(std::process::Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        command.creation_flags(0x0800_0000);
    }
    let output = match command.output() {
        Ok(output) => output,
        Err(error) => {
            return Response {
                error: Some(format!("failed to start HTTP transport: {error}")),
                ..Default::default()
            };
        }
    };
    if !output.status.success() {
        return Response {
            error: Some(format!(
                "HTTP transport failed: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            )),
            ..Default::default()
        };
    }
    parse(&output.stdout)
}

/// Parses the `curl -i` output: status line, headers, blank line, body.
pub fn parse(raw: &[u8]) -> Response {
    let Some(split) = raw
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
    else {
        return Response {
            error: Some("HTTP response has no header terminator".into()),
            ..Default::default()
        };
    };
    let head = String::from_utf8_lossy(&raw[..split]).into_owned();
    let mut lines = head.lines();
    let status = lines
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse::<i64>().ok())
        .unwrap_or(0);
    let headers = lines
        .filter_map(|line| {
            let (name, value) = line.split_once(':')?;
            Some((name.trim().to_ascii_lowercase(), value.trim().to_string()))
        })
        .collect();
    Response {
        status,
        headers,
        body: String::from_utf8_lossy(&raw[split + 4..]).into_owned(),
        error: None,
    }
}

pub fn get(url: &str, headers: &str) -> Result<Response, String> {
    let response = run("GET", url, None, headers, 0);
    finish(response)
}

pub fn post(url: &str, body: &str, headers: &str) -> Result<Response, String> {
    let response = run("POST", url, Some(body), headers, 0);
    finish(response)
}

/// GET with an explicit timeout in milliseconds (`<= 0` = default 60 s).
pub fn get_timeout(url: &str, headers: &str, timeout_ms: i64) -> Result<Response, String> {
    let response = run("GET", url, None, headers, timeout_ms);
    finish(response)
}

/// POST with an explicit timeout in milliseconds (`<= 0` = default 60 s).
pub fn post_timeout(url: &str, body: &str, headers: &str, timeout_ms: i64) -> Result<Response, String> {
    let response = run("POST", url, Some(body), headers, timeout_ms);
    finish(response)
}

/// Downloads a URL straight to a file (`curl -o`), so the bytes never pass
/// through a String and binary payloads survive.
///
/// Returns `Ok(bytes_written)` or `Err(message)`.
pub fn download(url: &str, path: &str, headers: &str, timeout_ms: i64) -> Result<i64, String> {
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return Err("HTTP URL must use http:// or https://".into());
    }
    let timeout_ms = if timeout_ms > 0 {
        timeout_ms
    } else {
        default_timeout_ms()
    };
    let mut command = Command::new(curl_binary());
    command
        .args(["-s", "-S", "-L", "--max-redirs", "5", "--max-time"])
        .arg(format!("{:.3}", timeout_ms as f64 / 1000.0))
        .arg("-o")
        .arg(path);
    for line in headers.lines().map(str::trim).filter(|line| !line.is_empty()) {
        command.arg("-H").arg(line);
    }
    command.arg(url);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        command.creation_flags(0x0800_0000);
    }
    let output = command.output().map_err(|error| format!("failed to start curl: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "download failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let size = std::fs::metadata(path).map(|m| m.len() as i64).unwrap_or(0);
    if size == 0 {
        return Err("download produced an empty file".into());
    }
    Ok(size)
}

fn finish(response: Response) -> Result<Response, String> {
    match &response.error {
        Some(error) => Err(error.clone()),
        None => Ok(response),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_timeout_is_sixty_seconds() {
        // Env manipulation is `unsafe` in edition 2024; this test is the only
        // place that touches it and runs single-threaded.
        unsafe {
            let previous = std::env::var("CANDLE_HTTP_TIMEOUT").ok();
            std::env::remove_var("CANDLE_HTTP_TIMEOUT");
            assert_eq!(default_timeout_ms(), 60_000);
            std::env::set_var("CANDLE_HTTP_TIMEOUT", "1500");
            assert_eq!(default_timeout_ms(), 1500);
            std::env::set_var("CANDLE_HTTP_TIMEOUT", "not-a-number");
            assert_eq!(default_timeout_ms(), 60_000);
            match previous {
                Some(value) => std::env::set_var("CANDLE_HTTP_TIMEOUT", value),
                None => std::env::remove_var("CANDLE_HTTP_TIMEOUT"),
            }
        }
    }

    #[test]
    fn parses_status_headers_and_body() {
        let raw = b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nX-Test: yes\r\n\r\n{\"a\":1}";
        let response = parse(raw);
        assert_eq!(response.status, 200);
        assert_eq!(response.header("x-test"), "yes");
        assert_eq!(response.body, "{\"a\":1}");
        assert!(response.ok());
    }
}
