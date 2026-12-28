//! Console stream operations shared by the interpreter and native runtime.
use std::io::{self, BufRead, IsTerminal, Write};

pub fn is_terminal(stream: i64) -> bool {
    match stream {
        0 => io::stdin().is_terminal(),
        1 => io::stdout().is_terminal(),
        2 => io::stderr().is_terminal(),
        _ => false,
    }
}

pub fn supports_color(to_error: bool) -> bool {
    let tty = is_terminal(if to_error { 2 } else { 1 });
    let no_color = std::env::var_os("NO_COLOR").is_some_and(|s| !s.is_empty());
    let dumb = std::env::var_os("TERM").as_deref() == Some(std::ffi::OsStr::new("dumb"));
    tty && !no_color && !dumb
}

fn write_to(mut out: impl Write, text: &[u8], newline: bool) -> io::Result<()> {
    out.write_all(text)?;
    if newline {
        out.write_all(b"\n")?;
    }
    out.flush()
}

pub fn write(text: &[u8], newline: bool, to_error: bool) -> io::Result<()> {
    // Keep the newline under the same lock as the text when parallel workers log.
    if to_error {
        write_to(io::stderr().lock(), text, newline)
    } else {
        write_to(io::stdout().lock(), text, newline)
    }
}

fn next_line(mut source: impl BufRead) -> io::Result<Option<String>> {
    let mut line = String::new();
    if source.read_line(&mut line)? == 0 {
        return Ok(None);
    }
    if line.ends_with('\n') {
        line.pop();
        if line.ends_with('\r') {
            line.pop();
        }
    }
    Ok(Some(line))
}

pub fn read_line() -> io::Result<Option<String>> {
    io::stdout().flush()?;
    next_line(io::stdin().lock())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn input_distinguishes_blank_line_eof_and_malformed_utf8() {
        let mut source = "烛😀  \r\n\n\r\r\nlast\r".as_bytes();
        for expected in ["烛😀  ", "", "\r", "last\r"] {
            assert_eq!(next_line(&mut source).unwrap().as_deref(), Some(expected));
        }
        assert!(next_line(&mut source).unwrap().is_none());
        let mut bad = &b"\xff\nOK\n"[..];
        assert_eq!(
            next_line(&mut bad).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        assert_eq!(next_line(&mut bad).unwrap().as_deref(), Some("OK"));
    }

    #[test]
    fn writes_and_flushes_prompts_without_a_newline() {
        let mut bytes = Vec::new();
        let mut writer = io::BufWriter::new(&mut bytes);
        write_to(&mut writer, b"> ", false).unwrap();
        assert_eq!(*writer.get_ref(), b"> ");
        write_to(&mut writer, "答".as_bytes(), true).unwrap();
        assert_eq!(*writer.get_ref(), "> 答\n".as_bytes());
    }
}
