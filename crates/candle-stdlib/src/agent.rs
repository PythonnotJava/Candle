//! Agent-oriented extras: logging, unified diff, channels and token estimates.

pub mod log {
    use std::cell::RefCell;

    thread_local! {
        static PATH: RefCell<String> = const { RefCell::new(String::new()) };
        static MIN: RefCell<i64> = const { RefCell::new(1) };
    }

    pub fn set_path(path: &str) {
        PATH.with(|slot| *slot.borrow_mut() = path.to_string());
    }

    pub fn set_level(level: i64) {
        MIN.with(|slot| *slot.borrow_mut() = level);
    }

    pub fn level() -> i64 {
        MIN.with(|slot| *slot.borrow())
    }

    fn name(level: i64) -> &'static str {
        match level {
            0 => "DEBUG",
            1 => "INFO",
            2 => "WARN",
            3 => "ERROR",
            _ => "LOG",
        }
    }

    /// Appends one line to the configured file, or writes to stderr when no
    /// file was set. Levels: 0 debug, 1 info, 2 warn, 3 error.
    pub fn write(level: i64, message: &str) {
        let min = MIN.with(|slot| *slot.borrow());
        if level < min {
            return;
        }
        let millis = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_millis())
            .unwrap_or(0);
        let line = format!("[{millis}] {} {message}", name(level));
        let path = PATH.with(|slot| slot.borrow().clone());
        if path.is_empty() {
            eprintln!("{line}");
        } else {
            let _ = crate::fsx::append_text(&path, &format!("{line}\n"));
        }
    }
}

pub mod diffx {
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    enum Op {
        Equal(usize, usize),
        Delete(usize),
        Insert(usize),
    }

    fn script(a: &[&str], b: &[&str]) -> Vec<Op> {
        let n = a.len();
        let m = b.len();
        if n.saturating_mul(m) > 4_000_000 {
            // Too large for the DP table: treat as full replace.
            let mut ops = Vec::with_capacity(n + m);
            for i in 0..n {
                ops.push(Op::Delete(i));
            }
            for j in 0..m {
                ops.push(Op::Insert(j));
            }
            return ops;
        }
        let width = m + 1;
        let mut dp = vec![0u32; (n + 1) * width];
        for i in (0..n).rev() {
            for j in (0..m).rev() {
                dp[i * width + j] = if a[i] == b[j] {
                    dp[(i + 1) * width + j + 1] + 1
                } else {
                    dp[(i + 1) * width + j].max(dp[i * width + j + 1])
                };
            }
        }
        let mut ops = Vec::new();
        let (mut i, mut j) = (0usize, 0usize);
        while i < n && j < m {
            if a[i] == b[j] {
                ops.push(Op::Equal(i, j));
                i += 1;
                j += 1;
            } else if dp[(i + 1) * width + j] >= dp[i * width + j + 1] {
                ops.push(Op::Delete(i));
                i += 1;
            } else {
                ops.push(Op::Insert(j));
                j += 1;
            }
        }
        while i < n {
            ops.push(Op::Delete(i));
            i += 1;
        }
        while j < m {
            ops.push(Op::Insert(j));
            j += 1;
        }
        ops
    }

    /// Unified diff of two texts (3 lines of context).
    pub fn unified(before: &str, after: &str) -> String {
        let a: Vec<&str> = before.lines().collect();
        let b: Vec<&str> = after.lines().collect();
        let ops = script(&a, &b);
        let changed: Vec<usize> = ops
            .iter()
            .enumerate()
            .filter(|(_, op)| !matches!(op, Op::Equal(..)))
            .map(|(index, _)| index)
            .collect();
        if changed.is_empty() {
            return String::new();
        }
        const CONTEXT: usize = 3;
        let mut hunks: Vec<(usize, usize)> = Vec::new();
        let mut start = changed[0].saturating_sub(CONTEXT);
        let mut end = changed[0];
        for &index in &changed[1..] {
            if index <= end + 2 * CONTEXT + 1 {
                end = index;
            } else {
                hunks.push((start, (end + CONTEXT).min(ops.len() - 1)));
                start = index.saturating_sub(CONTEXT);
                end = index;
            }
        }
        hunks.push((start, (end + CONTEXT).min(ops.len() - 1)));

        // old/new line numbers at each op position.
        let mut old_at = vec![0usize; ops.len() + 1];
        let mut new_at = vec![0usize; ops.len() + 1];
        let mut old_no = 1usize;
        let mut new_no = 1usize;
        for (index, op) in ops.iter().enumerate() {
            old_at[index] = old_no;
            new_at[index] = new_no;
            match op {
                Op::Equal(..) => {
                    old_no += 1;
                    new_no += 1;
                }
                Op::Delete(_) => old_no += 1,
                Op::Insert(_) => new_no += 1,
            }
        }
        old_at[ops.len()] = old_no;
        new_at[ops.len()] = new_no;

        let mut out = String::new();
        out.push_str("--- before\n+++ after\n");
        for (from, to) in hunks {
            let mut old_count = 0usize;
            let mut new_count = 0usize;
            for op in &ops[from..=to] {
                match op {
                    Op::Equal(..) => {
                        old_count += 1;
                        new_count += 1;
                    }
                    Op::Delete(_) => old_count += 1,
                    Op::Insert(_) => new_count += 1,
                }
            }
            out.push_str(&format!(
                "@@ -{},{} +{},{} @@\n",
                old_at[from], old_count, new_at[from], new_count
            ));
            for op in &ops[from..=to] {
                match *op {
                    Op::Equal(oi, _) => {
                        out.push(' ');
                        out.push_str(a[oi]);
                        out.push('\n');
                    }
                    Op::Delete(oi) => {
                        out.push('-');
                        out.push_str(a[oi]);
                        out.push('\n');
                    }
                    Op::Insert(ni) => {
                        out.push('+');
                        out.push_str(b[ni]);
                        out.push('\n');
                    }
                }
            }
        }
        out
    }

    /// Number of changed lines (deletions + insertions).
    pub fn changed(before: &str, after: &str) -> i64 {
        let a: Vec<&str> = before.lines().collect();
        let b: Vec<&str> = after.lines().collect();
        script(&a, &b)
            .iter()
            .filter(|op| !matches!(op, Op::Equal(..)))
            .count() as i64
    }
}

pub mod chan {
    use std::collections::{HashMap, VecDeque};
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};

    static TABLE: OnceLock<Mutex<HashMap<i64, VecDeque<String>>>> = OnceLock::new();
    static NEXT: OnceLock<Mutex<i64>> = OnceLock::new();

    fn table() -> &'static Mutex<HashMap<i64, VecDeque<String>>> {
        TABLE.get_or_init(|| Mutex::new(HashMap::new()))
    }

    /// Creates a queue and returns its id (> 0).
    pub fn open() -> i64 {
        let lock = NEXT.get_or_init(|| Mutex::new(1));
        let id = {
            let mut guard = lock.lock().unwrap();
            let id = *guard;
            *guard += 1;
            id
        };
        table().lock().unwrap().insert(id, VecDeque::new());
        id
    }

    /// Bound on queued messages per channel. `send` returns false when full so
    /// a dead consumer cannot grow memory without limit (`MsgQueue`'s doc has
    /// always claimed this bound; it was not actually enforced).
    pub const MAX_QUEUED: usize = 4096;

    pub fn send(id: i64, text: &str) -> bool {
        match table().lock().unwrap().get_mut(&id) {
            Some(queue) => {
                if queue.len() >= MAX_QUEUED {
                    return false;
                }
                queue.push_back(text.to_string());
                true
            }
            None => false,
        }
    }

    /// Pops one message. `timeout_ms` < 0 waits forever; returns None on timeout.
    pub fn recv(id: i64, timeout_ms: i64) -> Option<String> {
        let deadline = if timeout_ms >= 0 {
            Some(Instant::now() + Duration::from_millis(timeout_ms as u64))
        } else {
            None
        };
        loop {
            {
                let mut guard = table().lock().unwrap();
                let Some(queue) = guard.get_mut(&id) else {
                    return None;
                };
                if let Some(value) = queue.pop_front() {
                    return Some(value);
                }
            }
            if let Some(deadline) = deadline {
                if Instant::now() >= deadline {
                    return None;
                }
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// Messages waiting; -1 when the channel is unknown.
    pub fn pending(id: i64) -> i64 {
        match table().lock().unwrap().get(&id) {
            Some(queue) => queue.len() as i64,
            None => -1,
        }
    }

    pub fn close(id: i64) {
        table().lock().unwrap().remove(&id);
    }

    pub fn alive(id: i64) -> bool {
        table().lock().unwrap().contains_key(&id)
    }
}

pub mod tokens {
    fn is_cjk(ch: char) -> bool {
        let code = ch as u32;
        (0x2E80..=0xA4CF).contains(&code)
            || (0xAC00..=0xD7AF).contains(&code)
            || (0xF900..=0xFAFF).contains(&code)
            || (0xFF00..=0xFFEF).contains(&code)
    }

    /// Rough token estimate: one per CJK character, one per 4 Latin characters.
    /// It is an *estimate* (not a BPE tokenizer) meant for budget guards.
    pub fn estimate(text: &str) -> i64 {
        let mut total = 0i64;
        let mut run = 0i64;
        for ch in text.chars() {
            if is_cjk(ch) {
                if run > 0 {
                    total += (run + 3) / 4;
                    run = 0;
                }
                total += 1;
            } else if ch.is_whitespace() {
                if run > 0 {
                    total += (run + 3) / 4;
                    run = 0;
                }
            } else {
                run += 1;
            }
        }
        if run > 0 {
            total += (run + 3) / 4;
        }
        total
    }

    /// Longest prefix whose estimate is within `limit` tokens.
    pub fn truncate(text: &str, limit: i64) -> String {
        if limit <= 0 {
            return String::new();
        }
        let mut used = 0i64;
        let mut run = 0i64;
        let mut out = String::new();
        for ch in text.chars() {
            let cost;
            if is_cjk(ch) {
                cost = if run > 0 { (run + 3) / 4 } else { 0 } + 1;
                run = 0;
            } else if ch.is_whitespace() {
                cost = if run > 0 { (run + 3) / 4 } else { 0 };
                run = 0;
            } else {
                let before = (run + 3) / 4;
                run += 1;
                let after = (run + 3) / 4;
                cost = after - before;
            }
            if used + cost > limit {
                break;
            }
            used += cost;
            out.push(ch);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unified_diff_reports_changed_lines() {
        let before = "a\nb\nc\n";
        let after = "a\nB\nc\n";
        let text = diffx::unified(before, after);
        assert!(text.contains("-b"));
        assert!(text.contains("+B"));
        assert_eq!(diffx::changed(before, after), 2);
        assert_eq!(diffx::changed(before, before), 0);
    }

    #[test]
    fn channel_round_trips_a_message() {
        let id = chan::open();
        assert!(chan::send(id, "hi"));
        assert_eq!(chan::recv(id, 100).as_deref(), Some("hi"));
        assert!(chan::recv(id, 1).is_none());
        chan::close(id);
    }

    #[test]
    fn chan_send_stops_at_the_bound() {
        let id = chan::open();
        let mut accepted = 0;
        for _ in 0..(chan::MAX_QUEUED + 5) {
            if chan::send(id, "x") {
                accepted += 1;
            }
        }
        assert_eq!(accepted, chan::MAX_QUEUED);
        assert_eq!(chan::pending(id), chan::MAX_QUEUED as i64);
        chan::close(id);
    }

    #[test]
    fn token_estimate_counts_cjk_and_latin() {
        assert!(tokens::estimate("hello world") > 0);
        assert_eq!(tokens::estimate("中文"), 2);
        assert_eq!(tokens::truncate("abcdefghij", 1), "abcd");
    }
}
