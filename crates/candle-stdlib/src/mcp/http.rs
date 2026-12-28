//! Single POST endpoint. No GET/DELETE session endpoints or legacy SSE.
use super::{
    protocol::{self, Sink},
    *,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use std::{
    io::{BufReader, Read},
    net::{IpAddr, TcpListener, TcpStream},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
    time::Duration,
};

pub(super) fn serve(server: Server, host: &str, port: u16) -> Result<(), String> {
    let ip = if host == "localhost" {
        IpAddr::from([127, 0, 0, 1])
    } else {
        host.parse::<IpAddr>()
            .map_err(|_| "expected IP address or localhost")?
    };
    let token = env::var("CANDLE_MCP_TOKEN").ok().filter(|t| !t.is_empty());
    if !ip.is_loopback() && token.is_none() {
        return Err("non-loopback HTTP requires CANDLE_MCP_TOKEN and a TLS reverse proxy".into());
    }
    let listener = TcpListener::bind((ip, port)).map_err(|e| e.to_string())?;
    let addr = listener.local_addr().map_err(|e| e.to_string())?;
    eprintln!("Candle MCP {VERSION} listening on http://{addr}/mcp");
    let state = Arc::new((server, token, AtomicUsize::new(0)));
    for client in listener.incoming() {
        let mut socket = client.map_err(|e| e.to_string())?;
        socket
            .set_read_timeout(Some(Duration::from_secs(10)))
            .map_err(|e| e.to_string())?;
        socket
            .set_write_timeout(Some(Duration::from_secs(10)))
            .map_err(|e| e.to_string())?;
        if state.2.fetch_add(1, Ordering::AcqRel) >= 32 {
            state.2.fetch_sub(1, Ordering::AcqRel);
            let _ = send(&mut socket, 429, None);
            continue;
        }
        let shared = state.clone();
        thread::spawn(move || {
            let _ = connection(&mut socket, &shared.0, shared.1.as_deref());
            // A rejection can race the client's body. FIN the response before
            // discarding a bounded tail so Windows won't reset the reply.
            let _ = socket.shutdown(std::net::Shutdown::Write);
            let _ = socket.set_read_timeout(Some(Duration::from_millis(80)));
            let _ = io::copy(&mut socket.take(MAX_BODY as u64), &mut io::sink());
            shared.2.fetch_sub(1, Ordering::AcqRel);
        });
    }
    Ok(())
}

fn send(socket: &mut TcpStream, status: u16, value: Option<&Value>) -> io::Result<()> {
    let reason = match status {
        200 => "OK",
        202 => "Accepted",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        413 => "Content Too Large",
        415 => "Unsupported Media Type",
        429 => "Too Many Requests",
        _ => "Error",
    };
    let body = value.map(ToString::to_string).unwrap_or_default();
    let extra = match status {
        405 => "Allow: POST\r\n",
        401 => "WWW-Authenticate: Bearer\r\n",
        _ => "",
    };
    write!(
        socket,
        "HTTP/1.1 {status} {reason}\r\n{extra}Connection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
}

struct Response<'a> {
    socket: &'a mut TcpStream,
    streaming: bool,
    failed: bool,
}
impl Sink for Response<'_> {
    fn cancelled(&mut self) -> bool {
        if self.failed {
            return true;
        }
        if !self.streaming {
            return false;
        }
        match self.socket.peek(&mut [0]) {
            Ok(n) => n == 0,
            Err(e) => !matches!(
                e.kind(),
                io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut | io::ErrorKind::Interrupted
            ),
        }
    }
    fn event(&mut self, value: &Value) {
        if self.failed {
            return;
        }
        if !self.streaming {
            self.streaming = true;
            if write!(self.socket,"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nX-Accel-Buffering: no\r\nConnection: close\r\n\r\n").is_err() {
                self.failed=true;return;
            }
        }
        self.failed = write!(self.socket, "data: {value}\n\n").is_err();
    }
}

fn decode(header: &str) -> Option<String> {
    if let Some(encoded) = header
        .strip_prefix("=?base64?")
        .and_then(|v| v.strip_suffix("?="))
    {
        String::from_utf8(STANDARD.decode(encoded).ok()?).ok()
    } else {
        Some(header.to_owned())
    }
}

fn chunked(reader: &mut impl BufRead) -> io::Result<Vec<u8>> {
    let mut data = Vec::new();
    for _ in 0..4096 {
        let fail = || io::Error::new(io::ErrorKind::InvalidData, "bad HTTP chunk");
        let head = line(reader, 128)?.ok_or_else(fail)?;
        let size =
            usize::from_str_radix(std::str::from_utf8(&head).map_err(|_| fail())?.trim(), 16)
                .map_err(|_| fail())?;
        if size > MAX_BODY - data.len() {
            return Err(fail());
        }
        let start = data.len();
        data.resize(start + size, 0);
        reader.read_exact(&mut data[start..])?;
        let mut end = [0; 2];
        reader.read_exact(&mut end)?;
        if end != *b"\r\n" {
            return Err(fail());
        }
        if size == 0 {
            return Ok(data);
        }
    }
    Err(io::Error::other("too many HTTP chunks"))
}

fn connection(socket: &mut TcpStream, server: &Server, token: Option<&str>) -> io::Result<()> {
    let address = socket.local_addr()?;
    let mut reader = BufReader::new(&mut *socket);
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        match line(&mut reader, 16384 - head.len()) {
            Ok(Some(buf)) => head.extend(buf),
            _ => return send(socket, 400, None),
        }
    }
    let mut headers = [httparse::EMPTY_HEADER; 64];
    let mut req = httparse::Request::new(&mut headers);
    if !matches!(req.parse(&head), Ok(httparse::Status::Complete(_))) {
        return send(socket, 400, None);
    }
    let mut h = std::collections::HashMap::new();
    for header in req.headers.iter() {
        let Ok(value) = std::str::from_utf8(header.value) else {
            return send(socket, 400, None);
        };
        let key = header.name.to_ascii_lowercase();
        if h.insert(key.clone(), value).is_some()
            && (key.starts_with("mcp-")
                || matches!(
                    key.as_str(),
                    "authorization"
                        | "origin"
                        | "host"
                        | "content-length"
                        | "transfer-encoding"
                        | "content-type"
                ))
        {
            return send(socket, 400, None);
        }
    }
    let get = |name: &str| h.get(name).copied();
    if let Some(origin) = get("origin") {
        let valid = origin == format!("http://{address}")
            || (address.ip().is_loopback()
                && origin == format!("http://localhost:{}", address.port()));
        if !valid {
            return send(socket, 403, None);
        }
    }
    if req.path != Some("/mcp") {
        return send(socket, 404, None);
    }
    if req.method != Some("POST") {
        return send(socket, 405, None);
    }
    if let Some(token) = token {
        if get("authorization").and_then(|s| s.strip_prefix("Bearer ")) != Some(token) {
            return send(socket, 401, None);
        }
    }
    if !get("content-type").is_some_and(|s| {
        s.split(';')
            .next()
            .unwrap()
            .trim()
            .eq_ignore_ascii_case("application/json")
    }) {
        return send(socket, 415, None);
    }
    let data = match (get("transfer-encoding"), get("content-length")) {
        (Some(s), None) if s.eq_ignore_ascii_case("chunked") => match chunked(&mut reader) {
            Ok(data) => data,
            Err(_) => return send(socket, 400, None),
        },
        (None, Some(length)) => {
            let Ok(size) = length.parse::<usize>() else {
                return send(socket, 400, None);
            };
            if size > MAX_BODY {
                return send(socket, 413, None);
            }
            let mut data = vec![0u8; size];
            reader.read_exact(&mut data)?;
            data
        }
        _ => return send(socket, 400, None),
    };
    let v = match protocol::parse(&data) {
        Ok(v) => v,
        Err(e) => return send(socket, 400, Some(&e)),
    };
    if v.get("id").is_none() {
        return send(socket, 202, None);
    }
    let params = &v["params"];
    let mismatch = |field| {
        protocol::error(
            &v["id"],
            -32020,
            &format!("Missing or mismatched {field} header"),
        )
    };
    for (field, body) in [
        ("mcp-protocol-version", &params["_meta"][protocol::PROTOCOL]),
        ("mcp-method", &v["method"]),
    ] {
        if get(field).is_none() || get(field) != body.as_str() {
            return send(socket, 400, Some(&mismatch(field)));
        }
    }
    let name = match v["method"].as_str() {
        Some("tools/call" | "prompts/get") => Some(&params["name"]),
        Some("resources/read") => Some(&params["uri"]),
        _ => None,
    };
    if let Some(value) = name {
        if value.as_str().is_none() || get("mcp-name").and_then(decode).as_deref() != value.as_str()
        {
            return send(socket, 400, Some(&mismatch("Mcp-Name")));
        }
    } else if get("mcp-name").is_some() {
        return send(socket, 400, Some(&mismatch("Mcp-Name")));
    }
    socket.set_read_timeout(Some(Duration::from_millis(1)))?;
    let mut response = Response {
        socket,
        streaming: false,
        failed: false,
    };
    let (status, result) = server.request(&v, &mut response);
    if response.streaming {
        if !response.cancelled() {
            response.event(&result);
        }
        Ok(())
    } else {
        send(response.socket, status, Some(&result))
    }
}
