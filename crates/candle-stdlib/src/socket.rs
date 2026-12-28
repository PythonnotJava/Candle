//! Blocking TCP and datagram primitives shared by the two Candle backends.
//! A handle holds an Arc across I/O, never a guard on the registry.
use std::{
    cell::RefCell,
    collections::HashMap,
    io::{self, ErrorKind, Read, Write},
    net::{Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs, UdpSocket},
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicBool, AtomicI64, Ordering},
    },
    time::{Duration, Instant},
};

const MAX_READ: i64 = 16 * 1024 * 1024;
const DATAGRAM_BUFFER: usize = 65536;

enum Transport {
    Stream {
        socket: TcpStream,
        reading: Mutex<()>,
        writing: Mutex<()>,
    },
    Listener(TcpListener),
    Datagram(UdpSocket),
}
struct Handle {
    transport: Transport,
    timeout: AtomicI64,
    closed: AtomicBool,
}
static NEXT: AtomicI64 = AtomicI64::new(1);
static SOCKETS: LazyLock<Mutex<HashMap<i64, Arc<Handle>>>> = LazyLock::new(Default::default);
thread_local! {
    static LAST_ERROR: RefCell<Option<io::Error>> = const { RefCell::new(None) };
    static SENDER: RefCell<Option<SocketAddr>> = const { RefCell::new(None) };
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(ErrorKind::InvalidInput, message)
}
fn closed() -> io::Error {
    io::Error::new(ErrorKind::NotConnected, "Socket is closed")
}
fn timed_out() -> io::Error {
    io::Error::new(ErrorKind::TimedOut, "Socket operation timed out")
}
fn call<T: Default>(operation: impl FnOnce() -> io::Result<T>) -> T {
    match operation() {
        Ok(value) => {
            LAST_ERROR.set(None);
            value
        }
        Err(error) => {
            LAST_ERROR.set(Some(error));
            T::default()
        }
    }
}

pub fn ok() -> bool {
    LAST_ERROR.with_borrow(Option::is_none)
}
pub fn error() -> String {
    LAST_ERROR.with_borrow(|e| e.as_ref().map(ToString::to_string).unwrap_or_default())
}
pub fn timeout_error() -> bool {
    LAST_ERROR.with_borrow(|e| {
        matches!(
            e.as_ref().map(|v| v.kind()),
            Some(ErrorKind::TimedOut | ErrorKind::WouldBlock)
        )
    })
}

fn register(transport: Transport, timeout: i64) -> i64 {
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let handle = Handle {
        transport,
        timeout: AtomicI64::new(timeout),
        closed: AtomicBool::new(false),
    };
    SOCKETS.lock().unwrap().insert(id, Arc::new(handle));
    id
}
fn lookup(id: i64) -> io::Result<Arc<Handle>> {
    SOCKETS.lock().unwrap().get(&id).cloned().ok_or_else(closed)
}
fn duration(ms: i64) -> io::Result<Option<Duration>> {
    if !(0..=i32::MAX as i64).contains(&ms) {
        return Err(invalid("Invalid socket timeout"));
    }
    Ok((ms > 0).then(|| Duration::from_millis(ms as u64)))
}
fn address(host: &str, port: i64, bind: bool) -> io::Result<(&str, u16)> {
    if host.is_empty() || !(0..=65535).contains(&port) || (!bind && port == 0) {
        return Err(invalid("Invalid socket address or port"));
    }
    Ok((host, port as u16))
}
fn stream(socket: TcpStream, timeout: i64) -> io::Result<i64> {
    socket.set_nonblocking(false)?;
    socket.set_read_timeout(duration(timeout)?)?;
    socket.set_write_timeout(duration(timeout)?)?;
    Ok(register(
        Transport::Stream {
            socket,
            reading: Mutex::new(()),
            writing: Mutex::new(()),
        },
        timeout,
    ))
}

pub fn connect(host: &str, port: i64, timeout: i64) -> i64 {
    call(|| {
        let addr = address(host, port, false)?;
        let Some(limit) = duration(timeout)? else {
            return stream(TcpStream::connect(addr)?, timeout);
        };
        let candidates = addr.to_socket_addrs()?;
        let start = Instant::now();
        let mut last = invalid("Host has no socket addresses");
        for candidate in candidates {
            let remaining = limit
                .checked_sub(start.elapsed())
                .filter(|d| !d.is_zero())
                .ok_or_else(timed_out)?;
            match TcpStream::connect_timeout(&candidate, remaining) {
                Ok(socket) => return stream(socket, timeout),
                Err(error) => last = error,
            }
        }
        Err(last)
    })
}

pub fn bind(host: &str, port: i64, timeout: i64, udp: bool) -> i64 {
    call(|| {
        let addr = address(host, port, true)?;
        duration(timeout)?;
        let resource = if udp {
            let socket = UdpSocket::bind(addr)?;
            socket.set_nonblocking(true)?;
            Transport::Datagram(socket)
        } else {
            let listener = TcpListener::bind(addr)?;
            listener.set_nonblocking(true)?;
            Transport::Listener(listener)
        };
        Ok(register(resource, timeout))
    })
}

// The portable listener API has no accept_timeout. Nonblocking readiness
// retries also let close wake pending accepts and UDP receives on all hosts.
fn retry<T>(handle: &Handle, mut operation: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    let start = Instant::now();
    let limit = duration(handle.timeout.load(Ordering::Relaxed))?;
    loop {
        if handle.closed.load(Ordering::Acquire) {
            return Err(closed());
        }
        match operation() {
            Err(e) if e.kind() == ErrorKind::WouldBlock => {}
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            result => return result,
        }
        let mut wait = Duration::from_millis(2);
        if let Some(limit) = limit {
            wait = wait.min(limit.checked_sub(start.elapsed()).ok_or_else(timed_out)?);
        }
        std::thread::sleep(wait);
    }
}

pub fn accept(id: i64) -> i64 {
    call(|| {
        let handle = lookup(id)?;
        let Transport::Listener(listener) = &handle.transport else {
            return Err(invalid("Expected a TCP listener"));
        };
        let (socket, _) = retry(&handle, || listener.accept())?;
        stream(socket, handle.timeout.load(Ordering::Relaxed))
    })
}

pub fn read(id: i64, count: i64, exact: bool) -> Vec<u8> {
    call(|| {
        if !(0..=MAX_READ).contains(&count) {
            return Err(invalid("TCP read size must be between 0 and 16777216"));
        }
        let handle = lookup(id)?;
        let Transport::Stream {
            socket, reading, ..
        } = &handle.transport
        else {
            return Err(invalid("Expected a TCP stream"));
        };
        let mut socket = socket;
        let _reader = reading.lock().unwrap();
        let mut bytes = vec![0; count as usize];
        if exact {
            socket.read_exact(&mut bytes)?;
        } else {
            let received = socket.read(&mut bytes)?;
            bytes.truncate(received);
        }
        Ok(bytes)
    })
}
pub fn write(id: i64, bytes: &[u8]) -> i64 {
    call(|| {
        let handle = lookup(id)?;
        let Transport::Stream {
            socket, writing, ..
        } = &handle.transport
        else {
            return Err(invalid("Expected a TCP stream"));
        };
        let mut socket = socket;
        let _writer = writing.lock().unwrap();
        socket.write_all(bytes)?;
        Ok(bytes.len() as i64)
    })
}
pub fn send_to(id: i64, host: &str, port: i64, bytes: &[u8]) -> i64 {
    call(|| {
        let handle = lookup(id)?;
        let Transport::Datagram(socket) = &handle.transport else {
            return Err(invalid("Expected a UDP socket"));
        };
        let addr = address(host, port, false)?;
        let ipv4 = socket.local_addr()?.is_ipv4();
        let dest = addr
            .to_socket_addrs()?
            .find(|a| a.is_ipv4() == ipv4)
            .ok_or_else(|| invalid("No matching UDP address family"))?;
        retry(&handle, || socket.send_to(bytes, dest)).map(|n| n as i64)
    })
}
pub fn receive(id: i64) -> Vec<u8> {
    SENDER.set(None);
    call(|| {
        let handle = lookup(id)?;
        let Transport::Datagram(socket) = &handle.transport else {
            return Err(invalid("Expected a UDP socket"));
        };
        let mut data = vec![0; DATAGRAM_BUFFER];
        let (count, sender) = retry(&handle, || socket.recv_from(&mut data))?;
        SENDER.set(Some(sender));
        data.truncate(count);
        Ok(data)
    })
}

fn endpoint(id: i64, which: i64) -> io::Result<SocketAddr> {
    if which == 2 {
        return SENDER.with_borrow(|slot| slot.ok_or_else(|| invalid("No UDP sender")));
    }
    match (&lookup(id)?.transport, which) {
        (Transport::Stream { socket, .. }, 0) => socket.local_addr(),
        (Transport::Stream { socket, .. }, 1) => socket.peer_addr(),
        (Transport::Listener(listener), 0) => listener.local_addr(),
        (Transport::Datagram(socket), 0) => socket.local_addr(),
        _ => Err(invalid("Invalid socket endpoint")),
    }
}
pub fn host(id: i64, which: i64) -> String {
    call(|| Ok(endpoint(id, which)?.ip().to_string()))
}
pub fn port(id: i64, which: i64) -> i64 {
    call(|| Ok(endpoint(id, which)?.port() as i64))
}

pub fn set_timeout(id: i64, timeout: i64) -> bool {
    call(|| {
        let handle = lookup(id)?;
        let limit = duration(timeout)?;
        if let Transport::Stream { socket, .. } = &handle.transport {
            socket.set_read_timeout(limit)?;
            socket.set_write_timeout(limit)?;
        }
        handle.timeout.store(timeout, Ordering::Relaxed);
        Ok(true)
    })
}
pub fn no_delay(id: i64, enabled: bool) -> bool {
    call(|| {
        let handle = lookup(id)?;
        let Transport::Stream { socket, .. } = &handle.transport else {
            return Err(invalid("Expected a TCP stream"));
        };
        socket.set_nodelay(enabled)?;
        Ok(true)
    })
}
pub fn finish(id: i64) -> bool {
    call(|| {
        let handle = lookup(id)?;
        let Transport::Stream { socket, .. } = &handle.transport else {
            return Err(invalid("Expected a TCP stream"));
        };
        socket.shutdown(Shutdown::Write)?;
        Ok(true)
    })
}
pub fn close(id: i64) {
    let resource = SOCKETS.lock().unwrap().remove(&id);
    if let Some(handle) = resource {
        handle.closed.store(true, Ordering::Release);
        if let Transport::Stream { socket, .. } = &handle.transport {
            let _ = socket.shutdown(Shutdown::Both);
        }
    }
    LAST_ERROR.set(None);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tcp_short_reads_half_close_and_endpoint_lifetimes() {
        let listener = bind("127.0.0.1", 0, 3000, false);
        assert!(listener > 0, "{}", error());
        let port_no = port(listener, 0);
        let peer = std::thread::spawn(move || {
            let server = accept(listener);
            assert!(server > 0, "{}", error());
            close(listener);
            assert_eq!(read(server, 6, true), b"abcdef");
            assert!(read(server, 1, false).is_empty());
            assert!(ok());
            assert_eq!(write(server, &[0, 0xff]), 2);
            close(server);
        });
        let client = connect("127.0.0.1", port_no, 3000);
        assert_eq!(port(client, 1), port_no);
        assert!(no_delay(client, true));
        assert_eq!(write(client, b"ab"), 2);
        assert_eq!(write(client, b"cdef"), 4);
        assert!(finish(client));
        assert_eq!(read(client, 2, true), [0, 255]);
        assert!(read(client, 1, true).is_empty());
        assert!(!ok() && !timeout_error());
        close(client);
        close(client);
        peer.join().unwrap();
    }

    #[test]
    fn bind_ipv6_if_available_and_preserve_empty_datagrams() {
        for ip in ["127.0.0.1", "::1"] {
            if ip == "::1" && UdpSocket::bind((ip, 0)).is_err() {
                continue;
            }
            let sender = bind(ip, 0, 2000, true);
            let receiver = bind(ip, 0, 2000, true);
            assert!(sender > 0 && receiver > 0, "{}", error());
            for payload in [&[][..], &[0, 255, 128], &vec![33; 8192]] {
                assert_eq!(
                    send_to(sender, ip, port(receiver, 0), payload),
                    payload.len() as i64
                );
                assert!(ok());
                assert_eq!(receive(receiver), payload);
                assert!(ok());
                assert_eq!(port(receiver, 2), port(sender, 0));
                assert_eq!(host(receiver, 2), ip);
            }
            close(sender);
            close(receiver);
        }
    }

    #[test]
    fn timeout_and_close_release_blocked_operations() {
        let listener = bind("127.0.0.1", 0, 20, false);
        assert_eq!(accept(listener), 0);
        assert!(timeout_error());
        assert!(set_timeout(listener, 0));
        let waiter = std::thread::spawn(move || {
            assert_eq!(accept(listener), 0);
            assert!(!ok() && !timeout_error());
        });
        close(listener);
        waiter.join().unwrap();
        assert!(ok()); // error state is local to the calling thread
    }

    #[test]
    fn invalid_sizes_and_expired_handles_are_rejected() {
        assert_eq!(bind("127.0.0.1", -1, 100, false), 0);
        assert!(!ok());
        assert_eq!(connect("127.0.0.1", 0, 100), 0);
        assert!(!ok());
        assert_eq!(bind("127.0.0.1", 0, -1, true), 0);
        assert!(!ok());
        assert!(read(0, MAX_READ + 1, false).is_empty());
        assert!(error().contains("size"));
        assert_eq!(write(0, b"closed"), 0);
        assert!(!ok());
    }
}
