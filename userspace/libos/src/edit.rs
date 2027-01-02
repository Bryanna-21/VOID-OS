//! The on-screen keyboard, the text it edits and how dragged text scrolls. Pure code,
//! shared by the apps and the host tests.
use crate::gfx::Rect;

const ROWS: [&[u8; 10]; 4] = [b"1234567890", b"qwertyuiop", b"asdfghjkl-", b"zxcvbnm,.?"];
/// What the top row and the punctuation give with SHIFT.
const SHIFTED_DIGITS: &[u8; 10] = b"!\"#%'()+=/";
pub const SPACE: u8 = b' ';
pub const ENTER: u8 = b'\n';
pub const DELETE: u8 = 8;
pub const SHIFT: u8 = 14;
/// Forty character keys, then SHIFT, SPACE, ENTER and DEL.
pub const KEYS: usize = 44;

/// SHIFT goes off, for one character, locked, and off again.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Shift {
    #[default]
    Off,
    Once,
    Locked,
}

impl Shift {
    /// Take the key that was tapped; returns what it types, if anything.
    pub fn tap(&mut self, key: u8) -> Option<u8> {
        if key == SHIFT {
            *self = match self {
                Shift::Off => Shift::Once,
                Shift::Once => Shift::Locked,
                Shift::Locked => Shift::Off,
            };
            return None;
        }
        // Spaces, new lines and corrections do not use up a single SHIFT.
        if *self == Shift::Once && !matches!(key, SPACE | ENTER | DELETE) {
            *self = Shift::Off;
        }
        Some(key)
    }
}

fn shifted(c: u8) -> u8 {
    match c {
        b'1' => SHIFTED_DIGITS[0],
        b'2'..=b'9' => SHIFTED_DIGITS[usize::from(c - b'1')],
        b'0' => SHIFTED_DIGITS[9],
        b'-' => b'_',
        b',' => b';',
        b'.' => b':',
        b'?' => b'*',
        _ => c.to_ascii_uppercase(),
    }
}

/// What key `i` types and where it sits inside `area`.
pub fn key(area: Rect, i: usize, shift: Shift) -> (u8, Rect) {
    let (code, column, row, span) = match i {
        0..40 => {
            let c = ROWS[i / 10][i % 10];
            let c = if shift == Shift::Off { c } else { shifted(c) };
            (c, i % 10, i / 10, 1)
        }
        40 => (SHIFT, 0, 4, 2),
        41 => (SPACE, 2, 4, 4),
        42 => (ENTER, 6, 4, 2),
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

/// A short single line being typed: a name, a number or a message.
#[derive(Clone, Copy)]
pub struct Field {
    buf: [u8; FIELD_MAX],
    len: usize,
    max: usize,
}

pub const FIELD_MAX: usize = 160;

impl Field {
    pub fn new(max: usize) -> Field {
        Field {
            buf: [0; FIELD_MAX],
            len: 0,
            max: max.min(FIELD_MAX),
        }
    }
    pub fn text(&self) -> &[u8] {
        &self.buf[..self.len]
    }
    /// Replace the contents with as much of `t` as fits.
    pub fn set(&mut self, t: &[u8]) {
        self.len = t.len().min(self.max);
        self.buf[..self.len].copy_from_slice(&t[..self.len]);
    }
    /// A key from the keyboard. ENTER types nothing.
    pub fn press(&mut self, key: u8) {
        if key == DELETE {
            self.len = self.len.saturating_sub(1);
        } else if (0x20..0x7f).contains(&key) && self.len < self.max {
            self.buf[self.len] = key;
            self.len += 1;
        }
    }
}

/// The first line shown after dragging a list: it was `first` when the finger came down
/// at `from`, and the finger is now at `to`. The content follows the finger.
pub fn scrolled(
    first: usize,
    from: usize,
    to: usize,
    line: usize,
    total: usize,
    visible: usize,
) -> usize {
    let moved = (from as isize - to as isize) / line.max(1) as isize;
    first
        .saturating_add_signed(moved)
        .min(total.saturating_sub(visible))
}

pub const NOTE_MAX: usize = 2000;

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
    use crate::gfx::glyph;

    #[test]
    fn keyboard_keys_are_distinct_and_stay_inside_their_area() {
        let area = Rect {
            x: 0,
            y: 421,
            w: 480,
            h: 307,
        };
        let mut typed = Vec::new();
        for shift in [Shift::Off, Shift::Once, Shift::Locked] {
            let keys: Vec<(u8, Rect)> = (0..KEYS).map(|i| key(area, i, shift)).collect();
            for (i, (code, r)) in keys.iter().enumerate() {
                assert!(r.x >= area.x && r.x + r.w <= area.x + area.w, "key {i}");
                assert!(r.y >= area.y && r.y + r.h <= area.y + area.h, "key {i}");
                for (other, o) in &keys[i + 1..] {
                    assert!(r.intersect(*o).is_none(), "{code} overlaps {other}");
                    assert_ne!(code, other);
                }
            }
            typed.extend(keys.iter().map(|k| k.0));
        }
        for c in (b'A'..=b'Z')
            .chain(b'a'..=b'z')
            .chain(b'0'..=b'9')
            .chain(*b" \n-,.?!\"#%'()+=/_;:*")
        {
            assert!(typed.contains(&c), "no key for {}", c as char);
        }
        // Every character that can be typed has a shape of its own.
        for c in typed.iter().filter(|c| c.is_ascii_graphic()) {
            assert_ne!(glyph(*c), glyph(0), "no shape for {}", *c as char);
        }
    }

    #[test]
    fn shift_is_used_once_or_locked() {
        let mut s = Shift::Off;
        assert_eq!(s.tap(SHIFT), None);
        assert_eq!(s.tap(SPACE), Some(SPACE));
        assert_eq!((s.tap(b'A'), s), (Some(b'A'), Shift::Off));
        s.tap(SHIFT);
        s.tap(SHIFT);
        assert_eq!((s.tap(b'B'), s), (Some(b'B'), Shift::Locked));
        s.tap(SHIFT);
        assert_eq!(s, Shift::Off);
    }

    #[test]
    fn scrolling_follows_the_finger_and_stops_at_the_ends() {
        // 40 lines, 10 visible, 30 pixels each.
        assert_eq!(scrolled(0, 500, 200, 30, 40, 10), 10);
        assert_eq!(scrolled(10, 200, 500, 30, 40, 10), 0);
        assert_eq!(scrolled(10, 200, 9000, 30, 40, 10), 0);
        assert_eq!(scrolled(10, 9000, 0, 30, 40, 10), 30);
        assert_eq!(scrolled(10, 100, 120, 30, 40, 10), 10);
        assert_eq!(scrolled(0, 500, 0, 30, 5, 10), 0);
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
