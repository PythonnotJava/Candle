//! Synchronous WebSocket client and local server shared by both backends.
//!
//! Clone the endpoint under the registry lock, then release that lock before
//! DNS, I/O or waiting for another operation on the same connection.
use std::cell::RefCell;
use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::net::{TcpListener, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};
use tungstenite::client::IntoClientRequest;
use tungstenite::protocol::{CloseFrame, WebSocketConfig, frame::coding::CloseCode};
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Error, Message, WebSocket};

type Result<T> = std::result::Result<T, String>;

#[derive(Clone, Copy)]
struct Options {
    timeout: Duration,
    limit: usize,
}

impl Options {
    fn new(timeout_ms: i64, limit: i64) -> Result<Self> {
        if timeout_ms <= 0 {
            return Err("WebSocket timeout must be positive".into());
        }
        if limit <= 0 || limit as u64 > (isize::MAX as u64 / 8) {
            return Err("invalid WebSocket frame limit".into());
        }
        Ok(Self {
            timeout: Duration::from_millis(timeout_ms as u64),
            limit: limit as usize,
        })
    }

    fn deadline(self) -> Result<Instant> {
        Instant::now()
            .checked_add(self.timeout)
            .ok_or_else(|| "invalid WebSocket timeout".into())
    }

    fn config(self) -> WebSocketConfig {
        WebSocketConfig::default()
            .read_buffer_size(8192)
            .write_buffer_size(0)
            .max_message_size(Some(self.limit))
            .max_frame_size(Some(self.limit))
    }
}

fn remaining(deadline: Instant) -> io::Result<Duration> {
    deadline
        .checked_duration_since(Instant::now())
        .filter(|d| !d.is_zero())
        .ok_or_else(|| io::Error::from(io::ErrorKind::TimedOut))
}

// Bound a complete operation, including fragmented frames and the HTTP/TLS
// handshake, rather than granting the full timeout to each partial read.
struct TimedStream {
    tcp: TcpStream,
    deadline: Instant,
}

impl Read for TimedStream {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.tcp.set_read_timeout(Some(remaining(self.deadline)?))?;
        self.tcp.read(buffer)
    }
}

impl Write for TimedStream {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        self.tcp
            .set_write_timeout(Some(remaining(self.deadline)?))?;
        self.tcp.write(buffer)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.tcp.flush()
    }
}

type Wire = WebSocket<MaybeTlsStream<TimedStream>>;

struct Connection {
    wire: Wire,
    options: Options,
}

struct Server {
    listener: TcpListener,
    options: Options,
    closed: AtomicBool,
}

#[derive(Clone)]
enum Endpoint {
    Listener(Arc<Server>),
    Peer(Arc<Mutex<Connection>>),
}

static ENDPOINTS: LazyLock<Mutex<HashMap<i64, Endpoint>>> = LazyLock::new(Mutex::default);
static NEXT: AtomicI64 = AtomicI64::new(1);

// The facade takes these fields immediately after a call. Per-thread storage
// keeps messages and failures independent even inside parallel sections.
#[derive(Default)]
struct Frame {
    text: String,
    bytes: Vec<u8>,
    code: i64,
}

thread_local! {
    static LAST_ERROR: RefCell<String> = const { RefCell::new(String::new()) };
    static FRAME: RefCell<Frame> = RefCell::default();
}

pub fn last_error() -> String {
    LAST_ERROR.with_borrow(Clone::clone)
}

pub fn take_text() -> String {
    FRAME.with_borrow_mut(|frame| std::mem::take(&mut frame.text))
}

pub fn take_bytes() -> Vec<u8> {
    FRAME.with_borrow_mut(|frame| std::mem::take(&mut frame.bytes))
}

pub fn close_code() -> i64 {
    FRAME.with_borrow(|frame| frame.code)
}

fn finish<T: Default>(result: Result<T>) -> T {
    match result {
        Ok(value) => {
            LAST_ERROR.with_borrow_mut(String::clear);
            value
        }
        Err(error) => {
            LAST_ERROR.set(error);
            T::default()
        }
    }
}

fn register(endpoint: Endpoint) -> i64 {
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    ENDPOINTS.lock().unwrap().insert(id, endpoint);
    id
}

fn register_peer(wire: Wire, options: Options) -> i64 {
    register(Endpoint::Peer(Arc::new(Mutex::new(Connection {
        wire,
        options,
    }))))
}

fn endpoint(id: i64) -> Result<Endpoint> {
    ENDPOINTS
        .lock()
        .unwrap()
        .get(&id)
        .cloned()
        .ok_or_else(|| "WebSocket is closed".into())
}

fn remove(id: i64) {
    ENDPOINTS.lock().unwrap().remove(&id);
}

pub fn is_open(id: i64) -> bool {
    ENDPOINTS.lock().unwrap().contains_key(&id)
}

fn io_error(error: io::Error) -> String {
    match error.kind() {
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => "WebSocket timeout".into(),
        _ => error.to_string(),
    }
}

pub fn connect(url: &str, timeout_ms: i64, limit: i64) -> i64 {
    finish((|| {
        let options = Options::new(timeout_ms, limit)?;
        let request = url.into_client_request().map_err(|e| e.to_string())?;
        let uri = request.uri();
        let port = match uri.scheme_str() {
            Some("ws") => uri.port_u16().unwrap_or(80),
            Some("wss") => uri.port_u16().unwrap_or(443),
            _ => return Err("WebSocket URL must start with ws:// or wss://".into()),
        };
        let host = uri
            .host()
            .ok_or("WebSocket URL is missing a host")?
            .trim_matches(['[', ']']);
        let deadline = options.deadline()?;
        let addresses = (host, port).to_socket_addrs().map_err(io_error)?;
        let mut failure = "WebSocket host has no addresses".to_string();
        for address in addresses {
            let timeout = remaining(deadline).map_err(io_error)?;
            match TcpStream::connect_timeout(&address, timeout) {
                Ok(tcp) => {
                    tcp.set_nodelay(true).map_err(io_error)?;
                    let stream = TimedStream { tcp, deadline };
                    let (wire, _) = tungstenite::client_tls_with_config(
                        request,
                        stream,
                        Some(options.config()),
                        None,
                    )
                    .map_err(|e| e.to_string())?;
                    return Ok(register_peer(wire, options));
                }
                Err(error) => failure = io_error(error),
            }
        }
        Err(failure)
    })())
}

pub fn bind(host: &str, port: i64, timeout_ms: i64, limit: i64) -> i64 {
    finish((|| {
        let options = Options::new(timeout_ms, limit)?;
        let port = u16::try_from(port).map_err(|_| "invalid WebSocket port")?;
        let listener = TcpListener::bind((host, port)).map_err(io_error)?;
        listener.set_nonblocking(true).map_err(io_error)?;
        Ok(register(Endpoint::Listener(Arc::new(Server {
            listener,
            options,
            closed: AtomicBool::new(false),
        }))))
    })())
}

fn server(id: i64) -> Result<Arc<Server>> {
    match endpoint(id)? {
        Endpoint::Listener(server) => Ok(server),
        _ => Err("expected WebSocket server".into()),
    }
}

pub fn port(id: i64) -> i64 {
    finish(server(id).and_then(|s| {
        s.listener
            .local_addr()
            .map(|a| i64::from(a.port()))
            .map_err(io_error)
    }))
}

pub fn accept(id: i64) -> i64 {
    finish((|| {
        let server = server(id)?;
        let deadline = server.options.deadline()?;
        loop {
            if server.closed.load(Ordering::Acquire) {
                return Err("WebSocket server is closed".into());
            }
            let time = remaining(deadline).map_err(io_error)?;
            match server.listener.accept() {
                Ok((tcp, _)) => {
                    tcp.set_nonblocking(false).map_err(io_error)?;
                    tcp.set_nodelay(true).map_err(io_error)?;
                    let stream = MaybeTlsStream::Plain(TimedStream { tcp, deadline });
                    let wire =
                        tungstenite::accept_with_config(stream, Some(server.options.config()))
                            .map_err(|e| e.to_string())?;
                    if server.closed.load(Ordering::Acquire) {
                        return Err("WebSocket server is closed".into());
                    }
                    return Ok(register_peer(wire, server.options));
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    std::thread::sleep(time.min(Duration::from_millis(2)));
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(io_error(e)),
            }
        }
    })())
}

fn with_peer<T>(id: i64, operation: impl FnOnce(&mut Wire, usize) -> Result<T>) -> Result<T> {
    let Endpoint::Peer(peer) = endpoint(id)? else {
        return Err("expected WebSocket connection".into());
    };
    let mut peer = peer
        .lock()
        .map_err(|_| "WebSocket connection unavailable")?;
    if !is_open(id) {
        return Err("WebSocket is closed".into());
    }
    let options = peer.options;
    let stream = match peer.wire.get_mut() {
        MaybeTlsStream::Plain(tcp) => tcp,
        MaybeTlsStream::Rustls(tls) => &mut tls.sock,
        _ => return Err("unsupported WebSocket transport".into()),
    };
    stream.deadline = options.deadline()?;
    operation(&mut peer.wire, options.limit)
}

fn send(id: i64, message: Message) -> bool {
    finish(with_peer(id, |wire, limit| {
        if message.len() > limit {
            return Err("WebSocket frame exceeds configured limit".into());
        }
        if matches!(message, Message::Ping(_) | Message::Pong(_)) && message.len() > 125 {
            return Err("WebSocket control frames allow at most 125 bytes".into());
        }
        wire.send(message).map_err(|e| {
            remove(id);
            e.to_string()
        })?;
        Ok(true)
    }))
}

pub fn send_text(id: i64, text: String) -> bool {
    send(id, Message::text(text))
}

pub fn send_bytes(id: i64, opcode: i64, bytes: Vec<u8>) -> bool {
    let message = match opcode {
        2 => Message::Binary(bytes.into()),
        9 => Message::Ping(bytes.into()),
        10 => Message::Pong(bytes.into()),
        _ => return finish(Err("invalid WebSocket opcode".into())),
    };
    send(id, message)
}

pub fn receive(id: i64) -> &'static str {
    let mut frame = Frame::default();
    let result = with_peer(id, |wire, _| {
        match wire.read() {
            Ok(Message::Text(text)) => {
                frame.text = text.to_string();
                Ok("text")
            }
            Ok(Message::Binary(bytes)) => {
                frame.bytes = bytes.to_vec();
                Ok("binary")
            }
            Ok(Message::Ping(bytes)) => {
                // tungstenite queues the corresponding pong during read().
                wire.flush().map_err(|e| {
                    remove(id);
                    e.to_string()
                })?;
                frame.bytes = bytes.to_vec();
                Ok("ping")
            }
            Ok(Message::Pong(bytes)) => {
                frame.bytes = bytes.to_vec();
                Ok("pong")
            }
            Ok(Message::Close(close)) => {
                if let Some(close) = close {
                    frame.code = i64::from(u16::from(close.code));
                    frame.text = close.reason.to_string();
                }
                // Flush the close reply before releasing the transport.
                let _ = wire.flush();
                remove(id);
                Ok("close")
            }
            Err(Error::Io(e))
                if matches!(
                    e.kind(),
                    io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                ) =>
            {
                Ok("timeout")
            }
            Err(Error::ConnectionClosed | Error::AlreadyClosed) => {
                remove(id);
                Ok("close")
            }
            Err(e) => {
                remove(id);
                Err(e.to_string())
            }
            Ok(Message::Frame(_)) => Err("unexpected raw WebSocket frame".into()),
        }
    });
    FRAME.set(frame);
    match result {
        Ok("timeout") => {
            LAST_ERROR.set("WebSocket timeout".into());
            "timeout"
        }
        Ok(kind) => finish(Ok(kind)),
        Err(error) => {
            LAST_ERROR.set(error);
            "error"
        }
    }
}

pub fn close(id: i64, code: i64, reason: String) -> bool {
    if !is_open(id) {
        return finish(Ok(true));
    }
    finish((|| {
        if let Endpoint::Listener(listener) = endpoint(id)? {
            listener.closed.store(true, Ordering::Release);
            remove(id);
            return Ok(true);
        }
        let code =
            CloseCode::from(u16::try_from(code).map_err(|_| "invalid WebSocket close code")?);
        if !code.is_allowed() || reason.len() > 123 {
            return Err("invalid WebSocket close code or reason".into());
        }
        with_peer(id, |wire, limit| {
            // A limit below two bytes still permits an empty close handshake.
            let frame = if limit < 2 && code == CloseCode::Normal && reason.is_empty() {
                None
            } else {
                if reason.len() + 2 > limit {
                    return Err("WebSocket close frame exceeds configured limit".into());
                }
                Some(CloseFrame {
                    code,
                    reason: reason.into(),
                })
            };
            let result = wire.close(frame);
            remove(id);
            result.map(|_| true).map_err(|e| e.to_string())
        })
    })())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;

    fn pair(server_limit: i64, client_limit: i64) -> (i64, i64) {
        let listener = bind("127.0.0.1", 0, 2000, server_limit);
        assert_ne!(listener, 0, "{}", last_error());
        let url = format!("ws://127.0.0.1:{}/echo?q=1", port(listener));
        let server = thread::spawn(move || {
            let peer = accept(listener);
            assert_ne!(peer, 0, "{}", last_error());
            assert!(close(listener, 1000, String::new()));
            peer
        });
        let client = connect(&url, 2000, client_limit);
        assert_ne!(client, 0, "{}", last_error());
        (server.join().unwrap(), client)
    }

    #[test]
    fn loopback_messages_control_frames_and_close() {
        let (server, client) = pair(256, 256);
        let task = thread::spawn(move || {
            assert_eq!(receive(server), "text");
            assert_eq!(take_text(), "你好\0Candle");
            assert!(send_bytes(server, 2, vec![0, 127, 128, 255]));
            assert_eq!(receive(server), "ping");
            assert_eq!(take_bytes(), vec![1, 2, 3]);
            assert!(send_bytes(server, 10, vec![9]));
            assert_eq!(receive(server), "close");
            assert_eq!(close_code(), 4001);
            assert_eq!(take_text(), "再见");
            assert!(!is_open(server));
        });
        assert!(send_text(client, "你好\0Candle".into()));
        assert_eq!(receive(client), "binary");
        assert_eq!(take_bytes(), vec![0, 127, 128, 255]);
        assert!(send_bytes(client, 9, vec![1, 2, 3]));
        assert_eq!(receive(client), "pong");
        assert_eq!(take_bytes(), vec![1, 2, 3]);
        assert_eq!(receive(client), "pong");
        assert_eq!(take_bytes(), vec![9]);
        assert!(close(client, 4001, "再见".into()));
        assert!(close(client, 1000, String::new()));
        assert!(!send_text(client, "closed".into()));
        assert!(!last_error().is_empty());
        task.join().unwrap();
    }

    #[test]
    fn deadlines_do_not_consume_future_messages() {
        let listener = bind("127.0.0.1", 0, 30, 128);
        assert_eq!(accept(listener), 0);
        assert!(last_error().contains("timeout"));
        assert!(is_open(listener));
        assert!(close(listener, 1000, String::new()));

        let (server, client) = pair(128, 128);
        let Endpoint::Peer(peer) = endpoint(server).unwrap() else {
            unreachable!()
        };
        peer.lock().unwrap().options.timeout = Duration::from_millis(40);
        assert_eq!(receive(server), "timeout");
        assert!(last_error().contains("timeout"));
        assert!(is_open(server));
        assert!(send_text(client, "after timeout".into()));
        assert_eq!(receive(server), "text");
        assert!(last_error().is_empty());
        assert_eq!(take_text(), "after timeout");
        assert!(close(client, 1000, String::new()));
        assert_eq!(receive(server), "close");
    }

    #[test]
    fn validity_checks_are_recoverable_and_peer_limit_is_enforced() {
        assert_eq!(bind("127.0.0.1", -1, 100, 8), 0);
        assert_eq!(bind("127.0.0.1", 0, 0, 8), 0);
        assert_eq!(connect("ftp://localhost", 100, 8), 0);
        assert_eq!(connect("ws://localhost", 100, 0), 0);
        let (server, client) = pair(4, 200);
        assert!(!send_bytes(client, 9, vec![0; 126]));
        assert!(!send_bytes(client, 2, vec![0; 201]));
        assert!(!send_bytes(client, 8, vec![]));
        assert!(!close(client, 1006, String::new()));
        assert!(!close(client, 1000, "你".repeat(42)));
        assert!(is_open(client));
        assert!(send_text(client, "1234".into()));
        assert_eq!(receive(server), "text");
        assert_eq!(take_text(), "1234");
        assert!(send_text(client, "12345".into()));
        assert_eq!(receive(server), "error");
        assert!(!last_error().is_empty());
        assert!(!is_open(server));
        let _ = close(client, 1000, String::new());
    }

    #[test]
    fn fragmented_messages_cannot_bypass_the_limit() {
        use tungstenite::protocol::frame::{
            Frame as WireFrame,
            coding::{Data, OpCode},
        };
        let (server, client) = pair(5, 200);
        for (op, last) in [(Data::Binary, false), (Data::Continue, true)] {
            let wire = WireFrame::message(vec![1, 2, 3], OpCode::Data(op), last);
            assert!(send(client, Message::Frame(wire)));
        }
        assert_eq!(receive(server), "error");
        assert!(!is_open(server));
        let _ = close(client, 1000, String::new());
    }

    #[test]
    fn failed_upgrades_release_tcp_and_keep_listener_available() {
        let listener = bind("127.0.0.1", 0, 250, 32);
        let addr = ("127.0.0.1", port(listener) as u16);
        for invalid in [true, false] {
            let mut raw = TcpStream::connect(addr).unwrap();
            raw.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            if invalid {
                raw.write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\n\r\n")
                    .unwrap();
            }
            assert_eq!(accept(listener), 0);
            assert!(!last_error().is_empty());
            assert!(is_open(listener));
            let mut response = Vec::new();
            // A reset or EOF means the failed upgrade no longer owns its peer.
            if let Err(e) = raw.read_to_end(&mut response) {
                assert_eq!(e.kind(), io::ErrorKind::ConnectionReset);
            }
        }
        let task = thread::spawn(move || accept(listener));
        let client = connect(&format!("ws://127.0.0.1:{}/", addr.1), 2000, 32);
        let server = task.join().unwrap();
        assert!(is_open(server));
        assert!(close(listener, 1000, String::new()));
        assert!(close(client, 1000, String::new()));
        assert_eq!(receive(server), "close");
    }

    #[test]
    fn closing_a_listener_releases_waiting_accept() {
        let listener = bind("127.0.0.1", 0, 4000, 32);
        let task = thread::spawn(move || {
            assert_eq!(accept(listener), 0);
            assert!(last_error().contains("closed"));
        });
        thread::sleep(Duration::from_millis(15));
        assert!(close(listener, 1000, String::new()));
        task.join().unwrap();
        assert!(!is_open(listener));
    }

    #[test]
    fn secure_urls_start_tls_and_never_fall_back_to_plain_http() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let addr = listener.local_addr().unwrap();
        let peer = thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut header = [0; 2];
            socket.read_exact(&mut header).unwrap();
            assert_eq!(header, [0x16, 0x03]);
        });
        assert_eq!(connect(&format!("wss://{addr}/"), 2000, 1024), 0);
        assert!(!last_error().is_empty());
        peer.join().unwrap();
    }
}
