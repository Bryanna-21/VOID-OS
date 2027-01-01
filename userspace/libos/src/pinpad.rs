//! The number pad a PIN is typed on, used by the lock screen and by SETTINGS. The digits
//! show as squares and are never printed.
use crate::abi::{PIN_MAX, PIN_MIN};
use crate::gfx::{CELL, Rect};
use crate::ui::{self, TOP, Ui};

const LABELS: [&[u8]; 12] = [
    b"1", b"2", b"3", b"4", b"5", b"6", b"7", b"8", b"9", b"DEL", b"0", b"OK",
];
const DELETE: usize = 9;
const OK: usize = 11;

/// The digits typed so far.
#[derive(Clone, Copy, Default)]
pub struct Pin {
    digits: [u8; PIN_MAX],
    len: usize,
}

impl Pin {
    pub fn get(&self) -> &[u8] {
        &self.digits[..self.len]
    }

    pub fn clear(&mut self) {
        *self = Pin::default();
    }

    /// Take the key in place `i`. True when OK was tapped on a long enough PIN.
    pub fn tap(&mut self, i: usize) -> bool {
        match i {
            DELETE => {
                self.len = self.len.saturating_sub(1);
                false
            }
            OK => self.len >= PIN_MIN,
            _ => {
                if self.len < PIN_MAX
                    && let Some(&&[digit]) = LABELS.get(i)
                {
                    self.digits[self.len] = digit;
                    self.len += 1;
                }
                false
            }
        }
    }
}

/// Width and height of one key, and the top left corner of the pad.
fn layout(ui: &Ui) -> (usize, usize, usize, usize) {
    let w = ((ui.width - 40) / 3).min(120);
    // Room above for the prompt and below for one more button.
    let h = ((ui.body().h - 196) / 4).min(80);
    (w, h, (ui.width - 3 * w) / 2, TOP + 130)
}

/// Key `i` of twelve: 1 to 9, DEL, 0, OK.
pub fn key(ui: &Ui, i: usize) -> Rect {
    let (w, h, x, y) = layout(ui);
    Rect {
        x: x + (i % 3) * w + 4,
        y: y + (i / 3) * h + 4,
        w: w - 8,
        h: h - 8,
    }
}

/// Where a screen may put its own button, such as CANCEL.
pub fn below(ui: &Ui) -> Rect {
    let (w, h, x, y) = layout(ui);
    Rect {
        x: x + 4,
        y: y + 4 * h + 8,
        w: 3 * w - 8,
        h: 48,
    }
}

/// The place of the key under a point.
pub fn key_at(ui: &Ui, x: usize, y: usize) -> Option<usize> {
    (0..LABELS.len()).find(|&i| key(ui, i).contains(x, y))
}

/// The place of the key that `button` is.
pub fn key_of(ui: &Ui, button: Rect) -> Option<usize> {
    (0..LABELS.len()).find(|&i| key(ui, i) == button)
}

fn centred(ui: &mut Ui, y: usize, colour: u32, text: &[u8]) {
    let fits = ui.width / (CELL * 2);
    let text = &text[..text.len().min(fits)];
    let x = (ui.width - text.len() * CELL * 2) / 2;
    ui.canvas.text(x, y, 2, colour, text);
}

pub fn draw(ui: &mut Ui, prompt: &[u8], message: &[u8], pin: &Pin) {
    centred(ui, TOP + 24, ui::WHITE, prompt);
    centred(ui, TOP + 54, ui::ACCENT, message);
    let left = (ui.width - PIN_MAX * 24) / 2;
    for i in 0..PIN_MAX {
        let (size, colour) = if i < pin.len {
            (14, ui::WHITE)
        } else {
            (6, ui::GREY)
        };
        let x = left + i * 24 + (24 - size) / 2;
        ui.canvas.rect(x, TOP + 100 - size / 2, size, size, colour);
    }
    for (i, label) in LABELS.iter().enumerate() {
        ui.button(key(ui, i), ui::PANEL, label, 2);
    }
}
