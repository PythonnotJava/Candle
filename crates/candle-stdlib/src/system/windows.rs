//! Read-only Windows provider. Fixed volumes use zero-access handles and
//! IOCTL_DISK_PERFORMANCE. They are not physical drives or process I/O.
use super::*;
use std::ptr::{null, null_mut};
use windows_sys::{
    Wdk::System::{
        SystemInformation::{NtQuerySystemInformation, SystemProcessorPerformanceInformation},
        SystemServices::RtlGetVersion,
    },
    Win32::{
        Foundation::{CloseHandle, FILETIME, INVALID_HANDLE_VALUE},
        NetworkManagement::{IpHelper::*, Ndis::IfOperStatusUp},
        Storage::FileSystem::*,
        System::{
            IO::DeviceIoControl,
            Ioctl::{DISK_PERFORMANCE, IOCTL_DISK_PERFORMANCE},
            Power::{CallNtPowerInformation, PROCESSOR_POWER_INFORMATION, ProcessorInformation},
            ProcessStatus::{K32GetPerformanceInfo, PERFORMANCE_INFORMATION},
            Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW},
            SystemInformation::{
                GetLogicalProcessorInformationEx, GetTickCount64, OSVERSIONINFOW,
                RelationProcessorCore,
            },
            Threading::{GetActiveProcessorCount, GetSystemTimes},
            WindowsProgramming::{
                DRIVE_FIXED, GetComputerNameW, SYSTEM_PROCESSOR_PERFORMANCE_INFORMATION,
            },
        },
    },
};

fn wide(buf: &[u16]) -> String {
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..n])
}
fn terminated(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn physical_cores() -> usize {
    let mut bytes = 0;
    unsafe {
        GetLogicalProcessorInformationEx(RelationProcessorCore, null_mut(), &mut bytes);
    }
    if !(8..=16_777_216).contains(&bytes) {
        return 0;
    }
    let mut data = vec![0u64; (bytes as usize).div_ceil(8)];
    if unsafe {
        GetLogicalProcessorInformationEx(
            RelationProcessorCore,
            data.as_mut_ptr().cast(),
            &mut bytes,
        )
    } == 0
    {
        return 0;
    }
    // Each entry has a common 8-byte header and a variable number of masks.
    let mut pos = 0;
    let mut count = 0;
    while pos + 8 <= bytes as usize {
        let size = unsafe {
            data.as_ptr()
                .cast::<u8>()
                .add(pos + 4)
                .cast::<u32>()
                .read_unaligned()
        } as usize;
        if size < 8 || size > bytes as usize - pos {
            return 0;
        }
        count += 1;
        pos += size;
    }
    count
}
pub(super) fn identity() -> Identity {
    let mut os = OSVERSIONINFOW {
        dwOSVersionInfoSize: size_of::<OSVERSIONINFOW>() as u32,
        ..Default::default()
    };
    let version = if unsafe { RtlGetVersion(&mut os) } == 0 {
        format!(
            "{}.{}.{}",
            os.dwMajorVersion, os.dwMinorVersion, os.dwBuildNumber
        )
    } else {
        String::new()
    };
    let mut name = [0u16; 256];
    let mut length = name.len() as u32;
    let hostname = if unsafe { GetComputerNameW(name.as_mut_ptr(), &mut length) } != 0 {
        wide(&name)
    } else {
        String::new()
    };
    let key = terminated(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0");
    let mut processor = [0u16; 512];
    let mut bytes = size_of_val(&processor) as u32;
    let cpu = if unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key.as_ptr(),
            terminated("ProcessorNameString").as_ptr(),
            RRF_RT_REG_SZ,
            null_mut(),
            processor.as_mut_ptr().cast(),
            &mut bytes,
        )
    } == 0
    {
        wide(&processor).trim().to_owned()
    } else {
        String::new()
    };
    Identity {
        version,
        hostname,
        cpu,
        logical: unsafe { GetActiveProcessorCount(u16::MAX) } as usize,
        physical: physical_cores(),
    }
}

pub(super) fn uptime() -> i64 {
    unsafe { GetTickCount64() as i64 }
}

fn cpu(out: &mut Sample, n: usize) {
    let mut raw = vec![SYSTEM_PROCESSOR_PERFORMANCE_INFORMATION::default(); n];
    let mut bytes = 0;
    if n > 0
        && unsafe {
            NtQuerySystemInformation(
                SystemProcessorPerformanceInformation,
                raw.as_mut_ptr().cast(),
                size_of_val(raw.as_slice()) as u32,
                &mut bytes,
            )
        } == 0
        && bytes as usize == size_of_val(raw.as_slice())
    {
        for tick in raw {
            let total = (tick.KernelTime as u64).saturating_add(tick.UserTime as u64);
            let busy = total.saturating_sub(tick.IdleTime as u64);
            out.cores.push(CpuTime { total, busy });
            out.total.total = out.total.total.saturating_add(total);
            out.total.busy = out.total.busy.saturating_add(busy);
        }
    } else {
        out.errors.push("cpu.cores");
        let (mut idle, mut kernel, mut user) = (
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
        );
        if unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) } != 0 {
            let ticks = |v: FILETIME| ((v.dwHighDateTime as u64) << 32) | (v.dwLowDateTime as u64);
            let total = ticks(kernel) + ticks(user);
            out.total = CpuTime {
                total,
                busy: total.saturating_sub(ticks(idle)),
            };
        } else {
            out.errors.push("cpu.times");
        }
    }
    let mut power = vec![PROCESSOR_POWER_INFORMATION::default(); n];
    if n > 0
        && unsafe {
            CallNtPowerInformation(
                ProcessorInformation,
                null(),
                0,
                power.as_mut_ptr().cast(),
                size_of_val(power.as_slice()) as u32,
            )
        } == 0
    {
        out.frequency = power.iter().map(|item| item.CurrentMhz as i64).sum::<i64>() / n as i64;
        out.max_frequency = power
            .iter()
            .map(|item| item.MaxMhz as i64)
            .max()
            .unwrap_or(0);
    } else {
        out.errors.push("cpu.frequency");
    }
}

fn memory(out: &mut Sample) {
    let mut mem = PERFORMANCE_INFORMATION::default();
    if unsafe { K32GetPerformanceInfo(&mut mem, size_of_val(&mem) as u32) } == 0 {
        out.errors.push("memory");
        return;
    }
    let bytes = |n: usize| (n as u64).saturating_mul(mem.PageSize as u64);
    out.memory = json!({
        "total":bytes(mem.PhysicalTotal), "available":bytes(mem.PhysicalAvailable),
        "cached":bytes(mem.SystemCache), "committed":bytes(mem.CommitTotal),
        "commitLimit":bytes(mem.CommitLimit), "commitPeak":bytes(mem.CommitPeak),
        "kernelPaged":bytes(mem.KernelPaged), "kernelNonpaged":bytes(mem.KernelNonpaged),
        "pageSize":mem.PageSize,"processCount":mem.ProcessCount,"threadCount":mem.ThreadCount,
        "handleCount":mem.HandleCount
    });
}

fn performance(name: &str) -> Option<Io> {
    let path = terminated(&format!(r"\\.\{name}"));
    let handle = unsafe {
        CreateFileW(
            path.as_ptr(),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            null(),
            OPEN_EXISTING,
            0,
            null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return None;
    }
    let mut perf = DISK_PERFORMANCE::default();
    let mut bytes = 0;
    let ok = unsafe {
        DeviceIoControl(
            handle,
            IOCTL_DISK_PERFORMANCE,
            null(),
            0,
            (&mut perf as *mut DISK_PERFORMANCE).cast(),
            size_of_val(&perf) as u32,
            &mut bytes,
            null_mut(),
        )
    };
    unsafe {
        CloseHandle(handle);
    }
    if ok == 0 || bytes < size_of_val(&perf) as u32 {
        return None;
    }
    Some(Io {
        read: perf.BytesRead,
        written: perf.BytesWritten,
        idle: perf.IdleTime,
        time: perf.QueryTime,
        queue: perf.QueueDepth,
        read_time: perf.ReadTime,
        write_time: perf.WriteTime,
        reads: perf.ReadCount,
        writes: perf.WriteCount,
    })
}

fn volumes(out: &mut Sample) {
    let drives = unsafe { GetLogicalDrives() };
    if drives == 0 {
        out.errors.push("disks");
        return;
    }
    for i in 0..26 {
        if drives & (1 << i) == 0 {
            continue;
        }
        let name = format!("{}:", (b'A' + i) as char);
        let path = terminated(&format!("{name}\\"));
        if unsafe { GetDriveTypeW(path.as_ptr()) } != DRIVE_FIXED {
            continue;
        }
        let (mut available, mut total, mut free) = (0, 0, 0);
        let capacity =
            unsafe { GetDiskFreeSpaceExW(path.as_ptr(), &mut available, &mut total, &mut free) }
                != 0;
        let mut id = 0;
        let (mut label, mut fs) = ([0u16; 261], [0u16; 261]);
        unsafe {
            GetVolumeInformationW(
                path.as_ptr(),
                label.as_mut_ptr(),
                label.len() as u32,
                &mut id,
                null_mut(),
                null_mut(),
                fs.as_mut_ptr(),
                fs.len() as u32,
            );
        }
        let counters = performance(&name);
        if !capacity && !out.errors.contains(&"disks.capacity") {
            out.errors.push("disks.capacity");
        }
        if counters.is_none() && !out.errors.contains(&"disks.counters") {
            out.errors.push("disks.counters");
        }
        out.volumes.push(Volume {
            name,
            fs: wide(&fs),
            label: wide(&label),
            id,
            total: if capacity { total as i64 } else { -1 },
            free: if capacity { free as i64 } else { -1 },
            available: if capacity { available as i64 } else { -1 },
            counters,
        });
    }
}

fn network(out: &mut Sample) {
    let mut table = null_mut();
    if unsafe { GetIfTable2(&mut table) } != 0 || table.is_null() {
        out.errors.push("interfaces");
        return;
    }
    // The flexible array and every string belong to the IP Helper allocation.
    let count = unsafe { (*table).NumEntries as usize };
    let rows = unsafe {
        std::slice::from_raw_parts(
            std::ptr::addr_of!((*table).Table).cast::<MIB_IF_ROW2>(),
            count,
        )
    };
    let safe = |n: u64| i64::try_from(n).unwrap_or(-1);
    for r in rows {
        out.interfaces.push(Adapter {
            id: unsafe { r.InterfaceLuid.Value },
            index: r.InterfaceIndex,
            name: wide(&r.Alias),
            description: wide(&r.Description),
            up: r.OperStatus == IfOperStatusUp,
            loopback: r.Type == IF_TYPE_SOFTWARE_LOOPBACK,
            mtu: r.Mtu,
            received: safe(r.InOctets),
            sent: safe(r.OutOctets),
            rx_bps: safe(r.ReceiveLinkSpeed),
            tx_bps: safe(r.TransmitLinkSpeed),
        });
    }
    unsafe {
        FreeMibTable(table.cast());
    }
}
pub(super) fn collect(id: &Identity, mask: i64) -> Sample {
    let mut sample = Sample::default();
    if mask & 1 != 0 {
        cpu(&mut sample, id.logical);
    }
    if mask & 2 != 0 {
        memory(&mut sample);
    }
    if mask & 4 != 0 {
        volumes(&mut sample);
    }
    if mask & 8 != 0 {
        network(&mut sample);
    }
    sample
}
