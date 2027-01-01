//! Console and file helpers.
use crate::abi::*;
use crate::syscall::*;
use core::fmt::{self, Write};

struct Line {
    buf: [u8; 160],
    len: usize,
}
impl Write for Line {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        for &b in s.as_bytes() {
            if self.len < self.buf.len() {
                self.buf[self.len] = b;
                self.len += 1;
            }
        }
        Ok(())
    }
}

/// Print one line with a single system call, so lines from different CPUs do not mix.
pub fn print(args: fmt::Arguments) {
    let mut l = Line {
        buf: [0; 160],
        len: 0,
    };
    let _ = l.write_fmt(args);
    let _ = l.write_str("\n");
    write(&l.buf[..l.len]);
}

/// What the terminal should show for a typed byte.
#[derive(Debug, PartialEq, Eq)]
pub enum Typed {
    Echo(u8),
    Erase,
    /// The line is complete.
    Done,
    Ignore,
}

pub const LINE_MAX: usize = 128;

/// The line being typed at the console.
pub struct LineEditor {
    buf: [u8; LINE_MAX],
    len: usize,
    /// The last byte ended a line with CR, so a following LF belongs to it.
    after_cr: bool,
}

impl Default for LineEditor {
    fn default() -> Self {
        Self::new()
    }
}

impl LineEditor {
    pub const fn new() -> Self {
        LineEditor {
            buf: [0; LINE_MAX],
            len: 0,
            after_cr: false,
        }
    }

    pub fn push(&mut self, b: u8) -> Typed {
        let after_cr = core::mem::replace(&mut self.after_cr, b == b'\r');
        match b {
            b'\n' if after_cr => Typed::Ignore,
            b'\r' | b'\n' => Typed::Done,
            8 | 127 if self.len > 0 => {
                self.len -= 1;
                Typed::Erase
            }
            0x20..0x7f if self.len < LINE_MAX => {
                self.buf[self.len] = b;
                self.len += 1;
                Typed::Echo(b)
            }
            _ => Typed::Ignore,
        }
    }

    /// The finished line; the editor is empty afterwards.
    pub fn take(&mut self) -> &str {
        let len = core::mem::take(&mut self.len);
        // Only printable ASCII is ever stored.
        core::str::from_utf8(&self.buf[..len]).unwrap_or("")
    }

    /// Wait for a whole line, echoing it as it is typed.
    pub fn read_line(&mut self) -> &str {
        loop {
            let mut c = [0u8; 1];
            if console_read(&mut c) != 1 {
                sleep(1);
                continue;
            }
            match self.push(c[0]) {
                Typed::Echo(b) => {
                    write(&[b]);
                }
                Typed::Erase => {
                    write(b"\x08 \x08");
                }
                Typed::Done => break,
                Typed::Ignore => {}
            }
        }
        write(b"\n");
        self.take()
    }
}

/// Split off the first word; both halves without surrounding spaces.
pub fn word(s: &str) -> (&str, &str) {
    let s = s.trim();
    match s.split_once(' ') {
        Some((first, rest)) => (first, rest.trim_start()),
        None => (s, ""),
    }
}

/// Call `f` with the name of every file.
pub fn for_each_file(fs: usize, mut f: impl FnMut(&[u8])) -> Result<(), isize> {
    let mut name = [0u8; NAME_MAX];
    for i in 0.. {
        match list(fs, i, &mut name) {
            E_NOENT => break,
            n if n < 0 => return Err(n),
            n => f(&name[..n as usize]),
        }
    }
    Ok(())
}

/// Call `f` with the contents of a file, a piece at a time.
pub fn read_file(fs: usize, name: &str, mut f: impl FnMut(&[u8])) -> Result<(), isize> {
    let h = open(fs, name, 0);
    if h < 0 {
        return Err(h);
    }
    let h = h as usize;
    let mut buf = [0u8; 256];
    let result = loop {
        match read(h, &mut buf) {
            0 => break Ok(()),
            n if n < 0 => break Err(n),
            n => f(&buf[..n as usize]),
        }
    };
    close(h);
    result
}

/// Replace the contents of a file, creating it if need be.
pub fn write_file(fs: usize, name: &str, data: &[u8]) -> Result<(), isize> {
    let h = open(fs, name, OPEN_CREATE | OPEN_WRITE | OPEN_TRUNC);
    if h < 0 {
        return Err(h);
    }
    let h = h as usize;
    // One call takes only so much, so keep on until all of it is written.
    let mut done = 0;
    let result = loop {
        if done == data.len() {
            break Ok(());
        }
        match fwrite(h, &data[done..]) {
            n if n < 0 => break Err(n),
            0 => break Err(E_NOSPC),
            n => done += n as usize,
        }
    };
    close(h);
    result
}

/// A short description of an error number.
pub fn describe(error: isize) -> &'static str {
    match error {
        E_INVAL => "invalid argument",
        E_FAULT => "bad address",
        E_BADH => "bad handle",
        E_PERM => "permission denied",
        E_NOMEM => "out of memory",
        E_NOENT => "not found",
        E_NOSPC => "no space",
        E_AGAIN => "try again",
        E_EXEC => "not a program",
        E_PEER => "no peer",
        E_IO => "input/output error",
        E_OUTDATED => "a newer version is installed",
        _ => "unknown error",
    }
}

/// Copy a file to a name that is not taken. Nothing is left behind if it fails.
pub fn copy_file(fs: usize, from: &str, to: &str) -> Result<(), isize> {
    let there = open(fs, to, 0);
    if there >= 0 {
        close(there as usize);
        return Err(E_INVAL);
    }
    let source = open(fs, from, 0);
    if source < 0 {
        return Err(source);
    }
    let source = source as usize;
    let target = open(fs, to, OPEN_CREATE | OPEN_WRITE);
    if target < 0 {
        close(source);
        return Err(target);
    }
    let target = target as usize;
    let mut piece = [0u8; 512];
    let result = loop {
        let got = read(source, &mut piece);
        if got <= 0 {
            break if got == 0 { Ok(()) } else { Err(got) };
        }
        let put = fwrite(target, &piece[..got as usize]);
        if put != got {
            break Err(if put < 0 { put } else { E_NOSPC });
        }
    };
    close(source);
    close(target);
    if result.is_err() {
        remove(fs, to);
    }
    result
}

/// The part of a path that names its volume: "mnt/NAME/", or nothing for the system's.
fn volume(path: &str) -> &str {
    match path.strip_prefix("mnt/").and_then(|rest| rest.find('/')) {
        Some(end) => &path[..end + 5],
        None => "",
    }
}

/// Rename or move a file. Between two volumes it is copied and then removed.
pub fn move_file(fs: usize, from: &str, to: &str) -> Result<(), isize> {
    if volume(from) == volume(to) {
        let r = rename(fs, from, to);
        return if r < 0 { Err(r) } else { Ok(()) };
    }
    copy_file(fs, from, to)?;
    let r = remove(fs, from);
    if r < 0 { Err(r) } else { Ok(()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(e: &mut LineEditor, s: &[u8]) -> Vec<Typed> {
        s.iter().map(|&b| e.push(b)).collect()
    }

    #[test]
    fn line_editing() {
        let mut e = LineEditor::new();
        typed(&mut e, b"\x7flz\x08s\x1b");
        assert_eq!(e.push(b'\r'), Typed::Done);
        assert_eq!(e.take(), "ls");
        assert_eq!(e.push(b'\n'), Typed::Ignore); // the LF of CR LF
        assert_eq!(e.push(b'\n'), Typed::Done);
        assert_eq!(e.take(), "");
        typed(&mut e, &[b'a'; 500]);
        assert_eq!(e.take().len(), LINE_MAX);
    }

    #[test]
    fn words() {
        assert_eq!(word("  write a/b  two words "), ("write", "a/b  two words"));
        assert_eq!(word("ls"), ("ls", ""));
        assert_eq!(word(""), ("", ""));
    }
}
