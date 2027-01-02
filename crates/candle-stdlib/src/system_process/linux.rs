//! Linux procfs polling and pidfd-only control. Never fall back to signaling
//! a bare PID when a kernel or a sandbox does not support pidfds.
use super::{INVALID, Record, STALE, UNSUPPORTED};
use std::{
    collections::HashMap,
    fs,
    io::{self, Read},
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    path::Path,
};

fn errno(err: io::Error) -> i64 {
    match err.raw_os_error() {
        Some(libc::ENOSYS) => UNSUPPORTED,
        Some(code) => i64::from(code),
        None => i64::from(libc::EIO),
    }
}

pub(super) fn cores() -> usize {
    unsafe { libc::sysconf(libc::_SC_NPROCESSORS_ONLN).max(1) as usize }
}

fn properties(text: &str, key: &str) -> Option<i64> {
    text.lines().find_map(|line| {
        line.strip_prefix(key)?
            .split_whitespace()
            .next()?
            .parse()
            .ok()
    })
}

fn read_text(base: &Path, file: &str) -> String {
    fs::read_to_string(base.join(file)).unwrap_or_default()
}

struct Clock {
    hz: i64,
    boot: Option<i64>,
    page: i64,
}

/// The comm field is parenthesized and may itself contain spaces or ')'.
fn parse_stat(stat: &str, row: &mut Record, clock: &Clock) -> Option<()> {
    let (head, tail) = stat.rsplit_once(')')?;
    row.name = head.split_once('(')?.1.to_owned();
    let mut fields = tail.split_whitespace();
    let state = fields.next()?;
    if matches!(state, "Z" | "X" | "x") {
        return None;
    }
    // The remainder starts at field 4 (ppid). Parse only fields up to RSS.
    let mut fields = fields.map(|v| v.parse::<i64>().unwrap_or(-1));
    row.parent = fields.next()?;
    row.session = fields.nth(1)?;
    row.user_us = fields.nth(7)?.saturating_mul(1_000_000) / clock.hz;
    row.kernel_us = fields.next()?.saturating_mul(1_000_000) / clock.hz;
    row.priority = fields.nth(3)?;
    row.threads = fields.next()?;
    row.created = fields.nth(1)?;
    if let Some(boot) = clock.boot {
        row.started_ms = boot.saturating_mul(1000) + row.created.saturating_mul(1000) / clock.hz;
    }
    row.resident = fields.nth(1)?.saturating_mul(clock.page);
    Some(())
}

fn read(pid: i64, details: bool, accounts: &HashMap<i64, String>, clock: &Clock) -> Option<Record> {
    let base = std::path::PathBuf::from(format!("/proc/{pid}"));
    let mut row = Record::new(pid);
    let stat = match fs::read(base.join("stat")) {
        Ok(data) => data,
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
            row.error = errno(e);
            return Some(row);
        }
        Err(_) => return None,
    };
    parse_stat(&String::from_utf8_lossy(&stat), &mut row, clock)?;
    let status = read_text(&base, "status");
    row.peak = properties(&status, "VmHWM:").map_or(-1, |n| n.saturating_mul(1024));
    let io = read_text(&base, "io");
    row.read = properties(&io, "rchar:").unwrap_or(-1);
    row.write = properties(&io, "wchar:").unwrap_or(-1);
    if details {
        if let Ok(fds) = fs::read_dir(base.join("fd")) {
            row.handles = fds.count() as i64;
        }
        if let Some(uid) = properties(&status, "Uid:") {
            row.user = accounts
                .get(&uid)
                .cloned()
                .unwrap_or_else(|| uid.to_string());
        }
        if let Ok(path) = fs::read_link(base.join("exe")) {
            row.path = path.to_string_lossy().into_owned();
        }
        if let Ok(file) = fs::File::open(base.join("cmdline")) {
            // Limit allocation even if a user process rewrites its argv space.
            let mut cmd = Vec::new();
            if file.take(131_072).read_to_end(&mut cmd).is_ok() {
                row.command = String::from_utf8_lossy(&cmd)
                    .trim_end_matches('\0')
                    .replace('\0', " ");
            }
        }
    }
    Some(row)
}

fn clocks() -> Result<Clock, i64> {
    let hz = unsafe { libc::sysconf(libc::_SC_CLK_TCK) as i64 };
    let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) as i64 };
    if hz <= 0 || page <= 0 {
        return Err(UNSUPPORTED);
    }
    Ok(Clock {
        hz,
        page,
        boot: properties(&read_text(Path::new("/proc"), "stat"), "btime "),
    })
}

pub(super) fn snapshot(pid: i64, details: bool) -> Result<Vec<Record>, i64> {
    let clock = clocks()?;
    let mut accounts = HashMap::new();
    if details {
        for line in read_text(Path::new("/etc"), "passwd").lines() {
            let mut parts = line.split(':');
            if let (Some(name), Some(uid)) = (
                parts.next(),
                parts.nth(1).and_then(|s| s.parse::<i64>().ok()),
            ) {
                accounts.insert(uid, name.to_owned());
            }
        }
    }
    if pid >= 0 {
        return Ok(read(pid, details, &accounts, &clock).into_iter().collect());
    }
    Ok(fs::read_dir("/proc")
        .map_err(errno)?
        .flatten()
        .filter_map(|entry| {
            let id: i64 = entry.file_name().to_str()?.parse().ok()?;
            read(id, details, &accounts, &clock)
        })
        .collect())
}

pub(super) fn control(id: u32, created: i64, op: i64, value: i64) -> i64 {
    if id > i32::MAX as u32 {
        return INVALID;
    }
    let signal = match op {
        0 => 0,
        1 if u32::try_from(value).is_ok() => libc::SIGKILL,
        2 => libc::SIGSTOP,
        3 => libc::SIGCONT,
        4 | 5 => return UNSUPPORTED,
        _ => return INVALID,
    };
    let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, id as i32, 0u32) };
    if fd < 0 {
        return errno(io::Error::last_os_error());
    }
    let fd = unsafe { OwnedFd::from_raw_fd(fd as i32) };
    let mut observed = Record::new(i64::from(id));
    let Ok(stat) = fs::read(format!("/proc/{id}/stat")) else {
        return STALE;
    };
    let clock = Clock {
        hz: 1,
        page: 1,
        boot: None,
    };
    if parse_stat(&String::from_utf8_lossy(&stat), &mut observed, &clock).is_none()
        || observed.created != created
    {
        return STALE;
    }
    let result = unsafe {
        libc::syscall(
            libc::SYS_pidfd_send_signal,
            fd.as_raw_fd(),
            signal,
            std::ptr::null::<libc::siginfo_t>(),
            0u32,
        )
    };
    if result < 0 {
        errno(io::Error::last_os_error())
    } else {
        0
    }
}

#[cfg(test)]
#[test]
fn stat_handles_parentheses_and_offsets() {
    let stat =
        "123 (worker (1) )) S 91 12 14 7 8 9 10 11 12 13 14 15 16 17 18 -3 4 21 2200 23 24 25";
    let mut row = Record::new(123);
    parse_stat(
        stat,
        &mut row,
        &Clock {
            hz: 100,
            page: 4096,
            boot: Some(10),
        },
    )
    .unwrap();
    assert_eq!(row.name, "worker (1) )");
    assert_eq!(
        (row.parent, row.session, row.priority, row.threads),
        (91, 14, -3, 4)
    );
    assert_eq!(
        (row.user_us, row.kernel_us, row.started_ms, row.resident),
        (140000, 150000, 32000, 98304)
    );
}
