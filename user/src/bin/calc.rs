//! The calculator.
#![cfg_attr(target_os = "none", no_std, no_main)]
use nebula_user::calc::Calc;
use nebula_user::gfx::{CELL, Rect};
use nebula_user::ui::{self, Screen, TOP, Ui};
use nebula_user::*;

const KEYS: &[u8; 16] = b"789/456*123-C0=+";

#[derive(Default)]
struct Calculator(Calc);

fn key(ui: &Ui, i: usize) -> Rect {
    let gap = 8;
    let w = (ui.width - 5 * gap) / 4;
    let h = (ui.body().h - 130 - 5 * gap) / 4;
    Rect {
        x: gap + (i % 4) * (w + gap),
        y: TOP + 130 + (i / 4) * (h + gap),
        w,
        h,
    }
}

impl Screen for Calculator {
    fn title(&self) -> &'static [u8] {
        b"CALC"
    }

    fn draw(&mut self, ui: &mut Ui) {
        let r = Rect {
            x: 8,
            y: TOP + 12,
            w: ui.width - 16,
            h: 106,
        };
        ui.canvas.rect(r.x, r.y, r.w, r.h, ui::BAR);
        let mut buf = [0; 16];
        let text = self.0.show(&mut buf);
        let x = (r.x + r.w).saturating_sub(16 + text.len() * CELL * 5);
        ui.canvas.text(x, r.y + 36, 5, ui::WHITE, text);
        for (i, k) in KEYS.iter().enumerate() {
            let fill = if k.is_ascii_digit() {
                ui::PANEL
            } else {
                ui::ACCENT
            };
            let r = key(ui, i);
            ui.button(r, fill, core::slice::from_ref(k), 4);
        }
    }

    fn button_at(&self, ui: &Ui, x: usize, y: usize) -> Option<Rect> {
        (0..16).map(|i| key(ui, i)).find(|r| r.contains(x, y))
    }

    fn press(&mut self, ui: &mut Ui, button: Rect) {
        if let Some(i) = (0..16).find(|&i| key(ui, i) == button) {
            self.0.key(KEYS[i]);
            let mut buf = [0; 16];
            let shown = self.0.show(&mut buf);
            println!("calc: {}", core::str::from_utf8(shown).unwrap_or("?"));
        }
    }
}

fn main(count: usize) -> usize {
    let Some([display]) = ui::grants(count) else {
        return 2;
    };
    let Some(mut screen) = Ui::open(display) else {
        return 3;
    };
    ui::run(&mut screen, &mut Calculator::default(), false);
    0
}

entry!(main);

#[cfg(not(target_os = "none"))]
fn main() {}
