use super::*;
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{self, BufWriter, Write},
};

/// Windows process user+kernel time (ns) and peak working set (bytes).
#[cfg(windows)]
pub(super) fn process() -> (u64, usize) {
    #[repr(C)]
    #[derive(Default)]
    struct Memory {
        size: u32,
        faults: u32,
        peak: usize,
        current: usize,
        quotas: [usize; 6],
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> isize;
        fn GetProcessTimes(
            p: isize,
            created: *mut u64,
            exit: *mut u64,
            kernel: *mut u64,
            user: *mut u64,
        ) -> i32;
        fn K32GetProcessMemoryInfo(p: isize, info: *mut Memory, bytes: u32) -> i32;
    }
    let (mut created, mut exit, mut kernel, mut user) = (0, 0, 0, 0);
    let mut mem = Memory {
        size: size_of::<Memory>() as u32,
        ..Memory::default()
    };
    // SAFETY: Windows pseudo-handle and correctly sized FILETIME / counters buffers.
    unsafe {
        let p = GetCurrentProcess();
        GetProcessTimes(p, &mut created, &mut exit, &mut kernel, &mut user);
        K32GetProcessMemoryInfo(p, &mut mem, mem.size);
    }
    ((kernel + user) * 100, mem.peak)
}
#[cfg(not(windows))]
pub(super) fn process() -> (u64, usize) {
    (0, 0)
}

pub(super) fn clean(name: &str) -> String {
    name.replace(['\t', '\r', '\n', '\0'], " ")
}

fn pe_sections(data: &[u8]) -> Option<Vec<(String, usize, usize)>> {
    fn u16at(d: &[u8], at: usize) -> Option<usize> {
        Some(u16::from_le_bytes(d.get(at..at + 2)?.try_into().ok()?) as usize)
    }
    fn u32at(d: &[u8], at: usize) -> Option<usize> {
        Some(u32::from_le_bytes(d.get(at..at + 4)?.try_into().ok()?) as usize)
    }
    if !data.starts_with(b"MZ") {
        return None;
    }
    let at = u32at(data, 60)?;
    if data.get(at..at + 4)? != b"PE\0\0" {
        return None;
    }
    let count = u16at(data, at + 6)?;
    let mut cursor = at + 24 + u16at(data, at + 20)?;
    let mut raw = 0usize;
    let mut sections = Vec::new();
    for _ in 0..count {
        let name = String::from_utf8_lossy(data.get(cursor..cursor + 8)?)
            .trim_end_matches('\0')
            .to_string();
        let size = u32at(data, cursor + 16)?;
        raw = raw.checked_add(size)?;
        sections.push((clean(&name), size, u32at(data, cursor + 8)?));
        cursor += 40;
    }
    sections.push(("Headers + other".into(), data.len().checked_sub(raw)?, 0));
    sections.sort_by_key(|v| std::cmp::Reverse(v.1));
    Some(sections)
}

pub(super) fn write(s: &Session, heap: &Heap, wall: u64) -> io::Result<()> {
    let (cpu, rss) = process();
    let exe = std::env::current_exe()?;
    let app = std::env::var("CANDLE_PROFILE_NAME").unwrap_or_else(|_| {
        exe.file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    });
    let len = exe.metadata()?.len();
    let file = File::create_new(&s.out)?;
    let mut out = BufWriter::new(file);
    let gc = s.gc.lock().unwrap();
    let mut events = s.log.lock().unwrap();
    events.sort_by_key(|e| e.start);
    let lost = s
        .attempted
        .load(Ordering::Relaxed)
        .saturating_sub(events.len());
    let cut = s.nodes.load(Ordering::Relaxed) > MAX_NODES;
    let mode = if s.names.is_empty() {
        "timeline"
    } else if std::env::var("CANDLE_PROFILE_MODE").as_deref() == Ok("focus") {
        "focus"
    } else {
        "calls"
    };
    writeln!(
        out,
        "CANDLE\t1\t{}\t{wall}\t{}\t{rss}\t{}\t{}\t{}\t{}\t{}\t{}\t{lost}\t{len}\t{mode}\t{}",
        clean(&app),
        cpu.saturating_sub(s.cpu_start),
        heap.allocations,
        heap.profile_peak,
        heap.objects.len(),
        heap.collections,
        gc.freed,
        gc.pause,
        cut as u8
    )?;
    let mut totals = BTreeMap::<u32, Cost>::new();
    let lanes = s.lanes.lock().unwrap();
    for lane in lanes.iter() {
        let l = lane.lock().unwrap();
        for (&id, cost) in &l.costs {
            let t = totals.entry(id).or_default();
            t.calls += cost.calls;
            t.total += cost.total;
            t.own += cost.own;
            t.max = t.max.max(cost.max);
        }
    }
    let mut rows: Vec<_> = totals.into_iter().collect();
    rows.sort_by_key(|&(_, ref c)| std::cmp::Reverse(c.own));
    for (id, c) in rows {
        let Some(name) = s.names.get(id as usize) else {
            continue;
        };
        writeln!(
            out,
            "F\t{id}\t{}\t{}\t{}\t{}\t{}",
            clean(name),
            c.calls,
            c.own,
            c.total,
            c.max
        )?;
    }
    let mut base = 0;
    for lane in lanes.iter() {
        let l = lane.lock().unwrap();
        for (i, n) in l.tree.iter().enumerate() {
            let parent = if n.parent == 0 { 0 } else { base + n.parent };
            writeln!(
                out,
                "N\t{}\t{parent}\t{}\t{}\t{}\t{}",
                base + i + 1,
                n.id,
                n.count,
                n.total,
                l.index
            )?;
        }
        base += l.tree.len();
    }
    for ((group, signal), name) in s.labels.lock().unwrap().iter() {
        writeln!(out, "L\t{group}\t{signal}\t{}", clean(name))?;
    }
    for e in events.iter() {
        writeln!(
            out,
            "T\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
            e.kind, e.lane, e.start, e.duration, e.group, e.a, e.b
        )?;
    }
    snapshot::write(&mut out, heap, &gc.last)?;
    if let Some(parts) = fs::read(&exe).ok().and_then(|bytes| pe_sections(&bytes)) {
        for (name, raw, mapped) in parts {
            writeln!(out, "B\t{name}\t{raw}\t{mapped}")?;
        }
    }
    writeln!(out, "END\t{}", events.len())?;
    out.flush()
}

#[cfg(test)]
mod tests {
    #[test]
    fn sections_include_every_byte() {
        assert!(super::pe_sections(b"MZ").is_none());
        let mut data = vec![0; 256];
        data[..2].copy_from_slice(b"MZ");
        data[60] = 64;
        data[64..68].copy_from_slice(b"PE\0\0");
        data[70] = 1;
        data[88..93].copy_from_slice(b".text");
        data[104] = 100;
        let sections = super::pe_sections(&data).unwrap();
        assert_eq!(sections[0].1, 156);
        assert_eq!(sections[1].1, 100);
    }
}
