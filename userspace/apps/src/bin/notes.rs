//! One note, typed on an on-screen keyboard and saved when you leave. It is given that one
//! file and can reach nothing else on the disk.
#![cfg_attr(target_os = "none", no_std, no_main)]
use libos::edit::{self, KEYS, NOTE_MAX, Note, Shift};
use libos::gfx::{CELL, Rect};
use libos::touch::Phase;
use libos::ui::{self, Screen, TOP, Text, Ui};
use libos::*;

/// Stored as a little-endian length followed by the text, so a shorter note does not
/// leave the end of a longer one behind.
struct Notes {
    file: usize,
    note: Note,
    changed: bool,
    failed: bool,
    shift: Shift,
    /// The first line shown after scrolling; `None` follows the end, where typing is.
    first: Option<usize>,
    /// Where a drag began, and the first line then.
    drag: Option<(usize, usize)>,
}

/// Height of a line of the note.
const LINE: usize = 24;

fn keyboard(ui: &Ui) -> Rect {
    let body = ui.body();
    let h = body.h * 9 / 20;
    Rect {
        y: body.y + body.h - h,
        h,
        ..body
    }
}

/// Characters across, and lines shown above the keyboard.
fn page(ui: &Ui) -> (usize, usize) {
    (
        (ui.width - 40) / (CELL * 2),
        (keyboard(ui).y - TOP - 50) / LINE,
    )
}

impl Notes {
    /// The number of lines, and the first one to show.
    fn view(&self, ui: &Ui) -> (usize, usize) {
        let (columns, rows) = page(ui);
        let total = self.note.lines(columns).count();
        let end = total.saturating_sub(rows);
        (total, self.first.map_or(end, |f| f.min(end)))
    }

    fn load(&mut self) {
        let mut stored = [0u8; 4 + NOTE_MAX];
        seek(self.file, 0);
        let got = read(self.file, &mut stored).max(0) as usize;
        if got >= 4 {
            let len = u32::from_le_bytes([stored[0], stored[1], stored[2], stored[3]]);
            self.note
                .load(&stored[4..got.min(4 + len.min(NOTE_MAX as u32) as usize)]);
        }
        println!("notes: loaded {} characters", self.note.text().len());
    }

    fn save(&mut self) {
        let text = self.note.text();
        let mut stored = [0u8; 4 + NOTE_MAX];
        stored[..4].copy_from_slice(&(text.len() as u32).to_le_bytes());
        stored[4..4 + text.len()].copy_from_slice(text);
        let size = 4 + text.len();
        seek(self.file, 0);
        self.failed = fwrite(self.file, &stored[..size]) != size as isize;
        if !self.failed {
            self.changed = false;
            println!("notes: saved {} characters", text.len());
        }
    }
}

impl Screen for Notes {
    fn title(&self) -> &'static [u8] {
        b"NOTES"
    }

    fn draw(&mut self, ui: &mut Ui) {
        let keys = keyboard(ui);
        let (columns, rows) = page(ui);
        let (total, first) = self.view(ui);
        for (row, line) in self.note.lines(columns).skip(first).take(rows).enumerate() {
            let y = TOP + 16 + row * LINE;
            ui.canvas.text(20, y, 2, ui::WHITE, line);
            // The cursor follows the last character.
            if first + row + 1 == total {
                ui.canvas
                    .rect(20 + line.len() * CELL * 2, y, 3, 14, ui::ACCENT);
            }
        }
        let state = if self.failed {
            "NOT SAVED"
        } else if self.changed {
            "EDITED"
        } else {
            "SAVED"
        };
        let count = Text::of(format_args!(
            "{state}  {}/{NOTE_MAX}",
            self.note.text().len()
        ));
        ui.canvas.text(20, keys.y - 22, 2, ui::GREY, count.get());
        for i in 0..KEYS {
            let (k, r) = edit::key(keys, i, self.shift);
            let one = [k];
            let label: &[u8] = match k {
                edit::SHIFT if self.shift == Shift::Locked => b"CAPS",
                edit::SHIFT => b"SHIFT",
                edit::SPACE => b"SPACE",
                edit::ENTER => b"ENTER",
                edit::DELETE => b"DEL",
                _ => &one,
            };
            let lit = k == edit::SHIFT && self.shift != Shift::Off;
            ui.button(r, if lit { ui::ACCENT } else { ui::PANEL }, label, 2);
        }
    }

    fn button_at(&self, ui: &Ui, x: usize, y: usize) -> Option<Rect> {
        let keys = keyboard(ui);
        (0..KEYS)
            .map(|i| edit::key(keys, i, self.shift).1)
            .find(|r| r.contains(x, y))
    }

    fn press(&mut self, ui: &mut Ui, button: Rect) {
        let keys = keyboard(ui);
        if let Some(k) = (0..KEYS)
            .map(|i| edit::key(keys, i, self.shift))
            .find(|k| k.1 == button)
            && let Some(c) = self.shift.tap(k.0)
        {
            self.note.press(c);
            self.changed = true;
            self.first = None;
        }
    }

    fn drag(&mut self, ui: &mut Ui, phase: Phase, _x: usize, y: usize) {
        if phase == Phase::Down {
            self.drag = (y < keyboard(ui).y).then(|| (y, self.view(ui).1));
            return;
        }
        let Some((from, first)) = self.drag else {
            return;
        };
        let (_, rows) = page(ui);
        let (total, shown) = self.view(ui);
        let next = edit::scrolled(first, from, y, LINE, total, rows);
        if next != shown {
            // Back at the end, new typing is followed again.
            self.first = (next + rows < total).then_some(next);
            ui.repaint(self);
        }
        if phase == Phase::Up {
            self.drag = None;
        }
    }

    fn close(&mut self) {
        if self.changed {
            self.save();
        }
    }
}

fn main(count: usize) -> usize {
    let Some([display, file]) = grants(count) else {
        return 2;
    };
    let Some(mut screen) = Ui::open(display) else {
        return 3;
    };
    let mut notes = Notes {
        file,
        note: Note::default(),
        changed: false,
        failed: false,
        shift: Shift::Off,
        first: None,
        drag: None,
    };
    notes.load();
    ui::run(&mut screen, &mut notes, false);
    // A failed save is reported to the launcher instead of passing silently.
    usize::from(notes.failed)
}

entry!(main);

#[cfg(not(target_os = "none"))]
fn main() {}
