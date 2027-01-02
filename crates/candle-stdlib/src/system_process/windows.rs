//! Windows process snapshots. Enumerate once, then query each requested
//! process using only PROCESS_QUERY_LIMITED_INFORMATION. Inaccessible system
//! rows remain visible, with error codes instead of fabricated counters.

use super::{INVALID, PROTECTED, Record, STALE, UNSUPPORTED};
use std::ptr::{null, null_mut};
use windows_sys::Win32::{
    Foundation::*,
    Security::{GetTokenInformation, LookupAccountSidW, TOKEN_QUERY, TOKEN_USER, TokenUser},
    System::{
        Diagnostics::ToolHelp::*,
        LibraryLoader::{GetModuleHandleW, GetProcAddress},
        ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX},
        RemoteDesktop::ProcessIdToSessionId,
        SystemInformation::GetSystemTimeAsFileTime,
        Threading::*,
    },
};

/// Owned kernel handle. No handle or borrowed OS memory crosses the ABI.
struct Owned(HANDLE);
impl Drop for Owned {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}

fn error() -> i64 {
    i64::from(unsafe { GetLastError() }).max(1)
}

fn open(id: u32, extra: u32) -> Result<Owned, i64> {
    let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | extra, 0, id) };
    if h.is_null() {
        Err(error())
    } else {
        Ok(Owned(h))
    }
}

pub(super) fn cores() -> usize {
    unsafe { GetActiveProcessorCount(ALL_PROCESSOR_GROUPS) as usize }
}

fn ticks(t: FILETIME) -> i64 {
    (i64::from(t.dwHighDateTime) << 32) | i64::from(t.dwLowDateTime)
}

fn times(h: HANDLE) -> Result<(i64, i64, i64), i64> {
    let (mut start, mut exit, mut kernel, mut user) = Default::default();
    if unsafe { GetProcessTimes(h, &mut start, &mut exit, &mut kernel, &mut user) } == 0 {
        return Err(error());
    }
    Ok((ticks(start), ticks(user) / 10, ticks(kernel) / 10))
}

fn wide(text: &[u16]) -> String {
    String::from_utf16_lossy(&text[..text.iter().position(|&c| c == 0).unwrap_or(text.len())])
}

fn owner(h: HANDLE) -> String {
    // TOKEN_USER contains a pointer to a SID in the same buffer. Keep it
    // aligned and alive until LookupAccountSidW finishes.
    unsafe {
        let mut token = null_mut();
        if OpenProcessToken(h, TOKEN_QUERY, &mut token) == 0 {
            return String::new();
        }
        let token = Owned(token);
        let mut storage = [0usize; 128];
        let mut bytes = 0;
        if GetTokenInformation(
            token.0,
            TokenUser,
            storage.as_mut_ptr().cast(),
            size_of_val(&storage) as u32,
            &mut bytes,
        ) == 0
        {
            return String::new();
        }
        let sid = (*storage.as_ptr().cast::<TOKEN_USER>()).User.Sid;
        let (mut name, mut domain) = ([0u16; 512], [0u16; 512]);
        let (mut n, mut d, mut kind) = (name.len() as u32, domain.len() as u32, 0);
        if LookupAccountSidW(
            null(),
            sid,
            name.as_mut_ptr(),
            &mut n,
            domain.as_mut_ptr(),
            &mut d,
            &mut kind,
        ) == 0
        {
            return String::new();
        }
        if d == 0 {
            wide(&name)
        } else {
            format!("{}\\{}", wide(&domain), wide(&name))
        }
    }
}

fn executable(h: HANDLE) -> String {
    let mut buf = [0u16; 1024];
    let mut n = buf.len() as u32;
    if unsafe { QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut n) } != 0 {
        return wide(&buf[..n as usize]);
    }
    if unsafe { GetLastError() } == ERROR_INSUFFICIENT_BUFFER {
        let mut long = vec![0u16; 32_768];
        n = long.len() as u32;
        if unsafe { QueryFullProcessImageNameW(h, 0, long.as_mut_ptr(), &mut n) } != 0 {
            return wide(&long[..n as usize]);
        }
    }
    String::new()
}

/// Optional NT information class 60 returns a counted string in our own
/// buffer. Do not request any access to the target's virtual memory.
fn command_line(h: HANDLE) -> String {
    type Query =
        unsafe extern "system" fn(HANDLE, i32, *mut std::ffi::c_void, u32, *mut u32) -> i32;
    unsafe {
        let dll = GetModuleHandleW(windows_sys::w!("ntdll.dll"));
        if dll.is_null() {
            return String::new();
        }
        let Some(proc) = GetProcAddress(dll, windows_sys::s!("NtQueryInformationProcess")) else {
            return String::new();
        };
        let query: Query = std::mem::transmute(proc);
        let mut needed = 0;
        query(h, 60, null_mut(), 0, &mut needed);
        if !(size_of::<UNICODE_STRING>()..=131_072).contains(&(needed as usize)) {
            return String::new();
        }
        let mut storage = vec![0usize; (needed as usize).div_ceil(size_of::<usize>())];
        if query(h, 60, storage.as_mut_ptr().cast(), needed, null_mut()) < 0 {
            return String::new();
        }
        let string = &*storage.as_ptr().cast::<UNICODE_STRING>();
        let offset = (string.Buffer as usize).wrapping_sub(storage.as_ptr() as usize);
        let length = usize::from(string.Length);
        if offset % 2 != 0
            || length % 2 != 0
            || offset > needed as usize
            || length > needed as usize - offset
        {
            return String::new();
        }
        let ptr = storage.as_ptr().cast::<u8>().add(offset).cast::<u16>();
        String::from_utf16_lossy(std::slice::from_raw_parts(ptr, length / 2))
    }
}

fn read(entry: &PROCESSENTRY32W, details: bool, cutoff: i64) -> Option<Record> {
    let id = entry.th32ProcessID;
    let mut row = Record::new(i64::from(id));
    row.name = wide(&entry.szExeFile);
    row.parent = i64::from(entry.th32ParentProcessID);
    row.threads = i64::from(entry.cntThreads);
    let mut session = 0;
    if unsafe { ProcessIdToSessionId(id, &mut session) } != 0 {
        row.session = i64::from(session);
    }
    let handle = match open(id, 0) {
        Ok(h) => h,
        Err(code) => {
            row.error = code;
            return Some(row);
        }
    };
    let h = handle.0;
    match times(h) {
        Ok((created, user, kernel)) => {
            // Ignore a PID that has been reassigned since enumeration.
            if created > cutoff {
                return None;
            }
            row.created = created;
            row.started_ms = created / 10_000 - 11_644_473_600_000;
            row.user_us = user;
            row.kernel_us = kernel;
        }
        Err(code) => row.error = code,
    }
    unsafe {
        let mut count = 0;
        if GetProcessHandleCount(h, &mut count) != 0 {
            row.handles = i64::from(count);
        }
        let priority = GetPriorityClass(h);
        if priority != 0 {
            row.priority = i64::from(priority);
        }
        let mut memory = PROCESS_MEMORY_COUNTERS_EX::default();
        let size = size_of_val(&memory) as u32;
        memory.cb = size;
        if K32GetProcessMemoryInfo(
            h,
            (&mut memory as *mut PROCESS_MEMORY_COUNTERS_EX).cast(),
            size,
        ) != 0
        {
            row.resident = memory.WorkingSetSize as i64;
            row.peak = memory.PeakWorkingSetSize as i64;
            row.private_bytes = memory.PrivateUsage as i64;
        }
        let mut io = IO_COUNTERS::default();
        if GetProcessIoCounters(h, &mut io) != 0 {
            row.read = io.ReadTransferCount.min(i64::MAX as u64) as i64;
            row.write = io.WriteTransferCount.min(i64::MAX as u64) as i64;
        }
        let (mut mask, mut system) = (0, 0);
        if GetProcessAffinityMask(h, &mut mask, &mut system) != 0 {
            row.affinity = mask as i64;
        }
    }
    if details {
        row.path = executable(h);
        row.user = owner(h);
        row.command = command_line(h);
    }
    Some(row)
}

pub(super) fn snapshot(pid: i64, details: bool) -> Result<Vec<Record>, i64> {
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot == INVALID_HANDLE_VALUE {
        return Err(error());
    }
    let snapshot = Owned(snapshot);
    let mut cutoff = FILETIME::default();
    unsafe {
        GetSystemTimeAsFileTime(&mut cutoff);
    }
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut rows = Vec::new();
    let mut ok = unsafe { Process32FirstW(snapshot.0, &mut entry) };
    while ok != 0 {
        if pid < 0 || i64::from(entry.th32ProcessID) == pid {
            if let Some(row) = read(&entry, details, ticks(cutoff)) {
                rows.push(row);
            }
            if pid >= 0 {
                return Ok(rows);
            }
        }
        ok = unsafe { Process32NextW(snapshot.0, &mut entry) };
    }
    let code = error();
    if code == i64::from(ERROR_NO_MORE_FILES) {
        Ok(rows)
    } else {
        Err(code)
    }
}

/// Process-wide management uses an optional NT entry point. Never emulate
/// this by racing a loop over unrelated thread handles or changing privileges.
fn pause(h: HANDLE, resume: bool) -> i64 {
    type Change = unsafe extern "system" fn(HANDLE) -> i32;
    unsafe {
        let dll = GetModuleHandleW(windows_sys::w!("ntdll.dll"));
        if dll.is_null() {
            return UNSUPPORTED;
        }
        let name = if resume {
            windows_sys::s!("NtResumeProcess")
        } else {
            windows_sys::s!("NtSuspendProcess")
        };
        let Some(proc) = GetProcAddress(dll, name) else {
            return UNSUPPORTED;
        };
        let change: Change = std::mem::transmute(proc);
        let status = change(h);
        if status < 0 {
            i64::from(status as u32)
        } else {
            0
        }
    }
}

pub(super) fn control(id: u32, created: i64, op: i64, value: i64) -> i64 {
    let rights = match op {
        0 => 0,
        1 if u32::try_from(value).is_ok() => PROCESS_TERMINATE,
        2 | 3 => PROCESS_SUSPEND_RESUME,
        4 if matches!(value, 64 | 16384 | 32 | 32768 | 128) => PROCESS_SET_INFORMATION,
        5 if value != 0 && (usize::BITS == 64 || u32::try_from(value).is_ok()) => {
            PROCESS_SET_INFORMATION
        }
        _ => return INVALID,
    };
    let handle = match open(id, rights | PROCESS_SYNCHRONIZE) {
        Ok(h) => h,
        Err(code) => return code,
    };
    let h = handle.0;
    match times(h) {
        Ok((start, _, _)) if start == created => {}
        Ok(_) => return STALE,
        Err(code) => return code,
    }
    unsafe {
        match WaitForSingleObject(h, 0) {
            WAIT_OBJECT_0 => return STALE,
            WAIT_TIMEOUT => {}
            _ => return error(),
        }
        if op == 0 {
            return 0;
        }
        let mut critical = 0;
        if IsProcessCritical(h, &mut critical) == 0 {
            return error();
        }
        if critical != 0 {
            return PROTECTED;
        }
        let ok = match op {
            1 => TerminateProcess(h, value as u32),
            2 | 3 => return pause(h, op == 3),
            4 => SetPriorityClass(h, value as u32),
            5 => SetProcessAffinityMask(h, value as usize),
            _ => return INVALID,
        };
        if ok == 0 { error() } else { 0 }
    }
}
