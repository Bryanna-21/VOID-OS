//! The system log, `home/system.log`: one dated line per event. The newest lines are kept
//! when it is full.
use crate::abi::{OPEN_CREATE, OPEN_TRUNC, OPEN_WRITE};
use crate::ui::Text;

pub const PATH: &str = "home/system.log";
/// Longest the file may become.
pub const SIZE: usize = 2048;

/// Put `line` after `old` in `out`, dropping whole lines from the front of `old` until
/// both fit. Returns the length.
pub fn append(old: &[u8], line: &[u8], out: &mut [u8; SIZE]) -> usize {
    let line = &line[..line.len().min(SIZE - 1)];
    let room = SIZE - line.len() - 1;
    let mut from = 0;
    while old.len() - from > room {
        from = match old[from..].iter().position(|&b| b == b'\n') {
            Some(at) => from + at + 1,
            None => old.len(),
        };
    }
    let kept = &old[from..];
    out[..kept.len()].copy_from_slice(kept);
    out[kept.len()..kept.len() + line.len()].copy_from_slice(line);
    out[kept.len() + line.len()] = b'\n';
    kept.len() + line.len() + 1
}

/// Note an event, dated in local time (or by uptime on a machine with no clock). A log
/// that cannot be written is ignored: logging must not stop the system.
pub fn event(fs: usize, what: core::fmt::Arguments) {
    let now = crate::time();
    let what = Text::of(what);
    let what = core::str::from_utf8(what.get()).unwrap_or("");
    let line = if now.utc == 0 {
        Text::of(format_args!("up {}s {what}", crate::ticks() / 100))
    } else {
        let t = crate::calendar::date_time(now.local());
        Text::of(format_args!(
            "{:02}-{:02} {:02}:{:02} {what}",
            t.month, t.day, t.hour, t.minute
        ))
    };
    let file = crate::open(fs, PATH, OPEN_CREATE | OPEN_WRITE);
    if file < 0 {
        return;
    }
    let mut old = [0u8; SIZE];
    let got = crate::read(file as usize, &mut old).clamp(0, SIZE as isize) as usize;
    crate::close(file as usize);
    let mut new = [0u8; SIZE];
    let len = append(&old[..got], line.get(), &mut new);
    let file = crate::open(fs, PATH, OPEN_WRITE | OPEN_TRUNC);
    if file >= 0 {
        crate::fwrite(file as usize, &new[..len]);
        crate::close(file as usize);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_log_drops_its_oldest_whole_lines() {
        let mut out = [0; SIZE];
        let n = append(b"", b"first", &mut out);
        assert_eq!(&out[..n], b"first\n");
        let mut old = [b'a'; SIZE];
        for line in old.chunks_mut(64) {
            line[line.len() - 1] = b'\n';
        }
        let n = append(&old, b"newest", &mut out);
        assert!(n <= SIZE && n > SIZE - 64);
        assert!(out[..n].ends_with(b"a\nnewest\n"));
        assert_eq!(n % 64, 7);
        // Damage with no line ends at all is dropped whole.
        let n = append(&[b'z'; SIZE], b"ok", &mut out);
        assert_eq!(&out[..n], b"ok\n");
    }
}
