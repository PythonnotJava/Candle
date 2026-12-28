//! Scalar reads must not fight over a single reader count. Cache small copies,
//! never managed pointers, guards or strong references to large COW buffers.
use super::ArrayData;
use std::cell::RefCell;
use std::sync::atomic::{AtomicU64, Ordering};

const WIDTH: usize = 256;
const SLOTS: usize = 4;
static NEXT_TAG: AtomicU64 = AtomicU64::new(1);

struct Page {
    tag: u64,
    base: usize,
    last_miss: Option<(usize, usize)>,
    values: [f64; WIDTH],
}

impl Page {
    const EMPTY: Self = Self {
        tag: 0,
        base: 0,
        last_miss: None,
        values: [0.0; WIDTH],
    };
}

thread_local! {
    static PAGES: RefCell<[Page; SLOTS]> = const { RefCell::new([const { Page::EMPTY }; SLOTS]) };
}

impl ArrayData {
    /// The caller has checked the index against the immutable shape.
    #[inline]
    pub(super) fn read_flat(&self, index: usize) -> f64 {
        // An address is only a placement hint. Only a unique, nonzero tag
        // can authorize a hit, including after GC reuses an object's address.
        let addr = self as *const Self as usize;
        let base = index & !(WIDTH - 1);
        PAGES.with_borrow_mut(|pages| {
            let page = &mut pages[(addr >> 6) & (SLOTS - 1)];
            let tag = self.read_tag.load(Ordering::Acquire);
            if tag != 0 && page.tag == tag && page.base == base {
                return page.values[index - base];
            }
            self.read_miss(page, addr, base, index)
        })
    }

    #[inline(never)]
    fn read_miss(&self, page: &mut Page, addr: usize, base: usize, index: usize) -> f64 {
        let data = self.data.read().unwrap();
        // A single random read or read-modify-write should not copy a page.
        if page.last_miss.replace((addr, base)) != Some((addr, base)) {
            return data[index];
        }
        page.last_miss = None;
        // Recheck under the lock: a writer may have invalidated the old tag.
        let mut tag = self.read_tag.load(Ordering::Relaxed);
        if tag == 0 {
            // Never recycle a tag. If exhausted, remain on the locked path.
            let Ok(fresh) =
                NEXT_TAG.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
            else {
                return data[index];
            };
            tag =
                match self
                    .read_tag
                    .compare_exchange(0, fresh, Ordering::Release, Ordering::Relaxed)
                {
                    Ok(_) => fresh,
                    Err(installed) => installed,
                };
        }
        let count = WIDTH.min(self.size - base);
        page.values[..count].copy_from_slice(&data[base..base + count]);
        page.base = base;
        page.tag = tag;
        page.values[index - base]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Barrier, RwLock};

    fn array(value: f64) -> ArrayData {
        let size = WIDTH + 3;
        ArrayData {
            read_tag: AtomicU64::new(0),
            size,
            shape: vec![size as i64],
            data: RwLock::new(Arc::new(vec![value; size])),
        }
    }

    #[test]
    fn pages_do_not_survive_replacement_at_the_same_address() {
        let mut a = array(1.0);
        for expected in [1.0, 2.0] {
            assert_eq!(a.read_flat(0), expected);
            assert_eq!(a.read_flat(1), expected);
            assert_ne!(a.read_tag.load(Ordering::Relaxed), 0);
            assert_eq!(a.read_flat(2), expected);
            a = array(2.0);
        }
    }

    #[test]
    fn writes_invalidate_partial_pages_on_all_readers_even_after_detach() {
        let a = array(1.0);
        let snapshot = a.snapshot();
        let barrier = Barrier::new(5);
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    let mut results = Vec::new();
                    for _ in 0..3 {
                        barrier.wait();
                        let actual = [
                            a.read_flat(WIDTH),
                            a.read_flat(WIDTH + 1),
                            a.read_flat(WIDTH + 2),
                        ];
                        barrier.wait();
                        results.push(actual);
                    }
                    for (actual, expected) in results.into_iter().zip([1.0, 2.0, 3.0]) {
                        assert_eq!(actual, [expected; 3]);
                    }
                });
            }
            for value in [1.0, 2.0, 3.0] {
                if value != 1.0 {
                    a.update(|data| data.fill(value));
                }
                barrier.wait();
                barrier.wait();
            }
        });
        assert_eq!(snapshot[WIDTH + 2], 1.0);
    }
}
