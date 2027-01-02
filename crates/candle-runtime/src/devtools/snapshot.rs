use super::*;
use crate::ObjectPayload as P;
use std::io::{self, Write};
use std::mem::size_of;

// The number is a lower bound. Exclude spare allocator pages, opaque native
// handles and storage shared between array views.
fn tracked(payload: &P) -> usize {
    size_of::<CandleObject>()
        + match payload {
            P::String(crate::ManagedString::Heap { bytes, .. }) => bytes.len(),
            P::Type { name, .. } => name.len(),
            P::List { elements, .. } => elements.capacity() * size_of::<u64>(),
            P::Set { elements, .. } => elements.capacity() * size_of::<u64>(),
            P::Map { entries, .. } => entries.capacity() * 16,
            P::NativeBytes(b) => b.size(),
            P::Array(a) => {
                size_of::<crate::ArrayData>()
                    + if Arc::strong_count(&a.data.read().unwrap()) == 1 {
                        a.size * 8
                    } else {
                        0
                    }
            }
            P::Generator(g) => size_of::<crate::GeneratorData>() + g.slots.capacity() * 8,
            P::Future(f) => {
                size_of::<crate::FutureData>()
                    + f.slots.capacity() * 8
                    + f.continuations.capacity() * size_of::<crate::Continuation>()
            }
            P::Stream(f) => size_of::<crate::StreamData>() + f.slots.capacity() * 8,
            P::HttpResponse { body, .. } => body.capacity(),
            _ => 0,
        }
}

/// Aggregate anonymous heap references by source and target type. No object
/// addresses or payloads are serialized. The caller holds the heap mutex.
pub(super) fn write(
    out: &mut impl Write,
    heap: &Heap,
    last: &HashMap<u32, usize>,
) -> io::Result<()> {
    let mut counts = HashMap::<u32, (usize, usize)>::new();
    let mut edges = HashMap::<(u32, u32), usize>::new();
    let mut refs = Vec::new();
    for &addr in &heap.objects {
        // SAFETY: these are the collector's own object slots before shutdown.
        let object = unsafe { &*(addr as *const CandleObject) };
        let row = counts.entry(object.type_id).or_default();
        row.0 += 1;
        row.1 += tracked(&object.payload);
        refs.clear();
        Heap::trace_children(&object.payload, &mut refs);
        for &child in &refs {
            if heap.object_set.contains(&(child as usize)) {
                // SAFETY: trace_frame_slots can include integers. Validate first.
                let target = unsafe { (*child).type_id };
                *edges.entry((object.type_id, target)).or_default() += 1;
            }
        }
    }
    let registry = crate::type_registry().lock().unwrap();
    let mut rows: Vec<_> = counts.into_iter().collect();
    rows.sort_unstable_by_key(|&(id, (_, bytes))| (std::cmp::Reverse(bytes), id));
    for (id, (count, bytes)) in rows {
        let name = registry
            .get(&id)
            .map(|v| String::from_utf8_lossy(&v.1).into_owned())
            .unwrap_or_else(|| format!("Type#{id}"));
        writeln!(
            out,
            "O\t{id}\t{}\t{count}\t{bytes}\t{}",
            super::report::clean(&name),
            last.get(&id).copied().unwrap_or_default()
        )?;
    }
    let mut links: Vec<_> = edges.into_iter().collect();
    links.sort_unstable_by_key(|&(pair, n)| (std::cmp::Reverse(n), pair));
    for ((src, dst), count) in links {
        writeln!(out, "E\t{src}\t{dst}\t{count}")?;
    }
    Ok(())
}
