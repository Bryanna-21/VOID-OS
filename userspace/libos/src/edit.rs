//! The on-screen keyboard and the text it edits. Pure code, shared by the Notes app and
//! the host tests.
use crate::gfx::Rect;

pub const ROWS: [&[u8; 10]; 4] = [b"1234567890", b"QWERTYUIOP", b"ASDFGHJKL-", b"ZXCVBNM,.?"];
pub const SPACE: u8 = b' ';
pub const ENTER: u8 = b'\n';
pub const DELETE: u8 = 8;
/// Forty character keys, then SPACE, ENTER and DEL.
pub const KEYS: usize = 43;

/// What key `i` types and where it sits inside `area`.
pub fn key(area: Rect, i: usize) -> (u8, Rect) {
    let (code, column, row, span) = match i {
        0..40 => (ROWS[i / 10][i % 10], i % 10, i / 10, 1),
        40 => (SPACE, 0, 4, 5),
        41 => (ENTER, 5, 4, 3),
        _ => (DELETE, 8, 4, 2),
    };
    let (w, h) = (area.w / 10, area.h / 5);
    let rect = Rect {
        x: area.x + column * w + 2,
        y: area.y + row * h + 2,
        w: span * w - 4,
        h: h - 4,
    };
    (code, rect)
}

pub const NOTE_MAX: usize = 1000;

pub struct Note {
    buf: [u8; NOTE_MAX],
    len: usize,
}

impl Default for Note {
    fn default() -> Note {
        Note {
            buf: [0; NOTE_MAX],
            len: 0,
        }
    }
}

impl Note {
    pub fn text(&self) -> &[u8] {
        &self.buf[..self.len]
    }

    /// Apply one key. A full note ignores everything except DEL.
    pub fn press(&mut self, key: u8) {
        if key == DELETE {
            self.len = self.len.saturating_sub(1);
        } else if (key == ENTER || (b' '..=b'~').contains(&key)) && self.len < NOTE_MAX {
            self.buf[self.len] = key;
            self.len += 1;
        }
    }

    /// Replace the text with what was stored, dropping anything that could not be typed.
    pub fn load(&mut self, stored: &[u8]) {
        self.len = 0;
        for &b in stored {
            if b != DELETE {
                self.press(b);
            }
        }
    }

    /// The lines to show on a screen `columns` characters wide. The last one is where
    /// the next character goes.
    pub fn lines(&self, columns: usize) -> impl Iterator<Item = &[u8]> {
        let columns = columns.max(1);
        self.text().split(|&b| b == ENTER).flat_map(move |line| {
            let count = line.len().div_ceil(columns).max(1);
            (0..count).map(move |i| &line[i * columns..line.len().min((i + 1) * columns)])
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyboard_keys_are_distinct_and_stay_inside_their_area() {
        let area = Rect {
            x: 0,
            y: 421,
            w: 480,
            h: 307,
        };
        let keys: Vec<(u8, Rect)> = (0..KEYS).map(|i| key(area, i)).collect();
        for (i, (code, r)) in keys.iter().enumerate() {
            assert!(r.x >= area.x && r.x + r.w <= area.x + area.w, "key {i}");
            assert!(r.y >= area.y && r.y + r.h <= area.y + area.h, "key {i}");
            for (other, o) in &keys[i + 1..] {
                assert!(r.intersect(*o).is_none(), "{code} overlaps {other}");
                assert_ne!(code, other);
            }
        }
        for c in (b'A'..=b'Z').chain(b'0'..=b'9').chain(*b" \n-,.?") {
            assert!(keys.iter().any(|k| k.0 == c), "no key for {c}");
        }
    }

    #[test]
    fn note_edits_stays_in_bounds_and_wraps() {
        let mut note = Note::default();
        note.press(DELETE);
        assert_eq!(note.text(), b"");
        for &k in b"ABCD\nEF" {
            note.press(k);
        }
        note.press(0);
        note.press(200);
        assert_eq!(note.text(), b"ABCD\nEF");
        let lines: Vec<&[u8]> = note.lines(3).collect();
        assert_eq!(lines, [&b"ABC"[..], b"D", b"EF"]);
        note.press(ENTER);
        assert_eq!(note.lines(3).last(), Some(&b""[..]));
        note.press(DELETE);
        assert_eq!(note.text(), b"ABCD\nEF");

        for _ in 0..2 * NOTE_MAX {
            note.press(b'X');
        }
        assert_eq!(note.text().len(), NOTE_MAX);
        assert!(note.lines(0).count() > 0);

        note.load(b"HI\x08\0\xffTHERE");
        assert_eq!(note.text(), b"HITHERE");
        note.load(&[b'A'; 5000]);
        assert_eq!(note.text().len(), NOTE_MAX);
    }
}
