//! Draw with a finger.
#![cfg_attr(target_os = "none", no_std, no_main)]
use nebula_user::gfx::Rect;
use nebula_user::touch::Phase;
use nebula_user::ui::{self, Screen, TOP, Ui};
use nebula_user::*;

const MAX_POINTS: usize = 4000;

/// The strokes are kept so that redrawing the screen does not lose them.
struct Paint {
    points: [(u16, u16, bool); MAX_POINTS],
    len: usize,
}

fn clear_button(ui: &Ui) -> Rect {
    Rect {
        x: ui.width - 110,
        y: TOP + 10,
        w: 100,
        h: 44,
    }
}

fn area(ui: &Ui) -> Rect {
    let body = ui.body();
    Rect {
        y: body.y + 64,
        h: body.h - 64,
        ..body
    }
}

impl Paint {
    /// Draw the segment that ends at point `i`.
    fn segment(&self, ui: &mut Ui, i: usize) -> Option<Rect> {
        let (x, y, joined) = self.points[i];
        let to = (x as usize, y as usize);
        let from = if joined && i > 0 {
            (self.points[i - 1].0 as usize, self.points[i - 1].1 as usize)
        } else {
            to
        };
        let clip = area(ui);
        ui.canvas.stroke(from, to, 9, clip, ui::ACCENT)
    }
}

impl Screen for Paint {
    fn title(&self) -> &'static [u8] {
        b"PAINT"
    }

    fn draw(&mut self, ui: &mut Ui) {
        ui.canvas
            .text(12, TOP + 25, 2, ui::GREY, b"DRAW WITH A FINGER");
        let clear = clear_button(ui);
        ui.button(clear, ui::PANEL, b"CLEAR", 2);
        for i in 0..self.len {
            self.segment(ui, i);
        }
    }

    fn button_at(&self, ui: &Ui, x: usize, y: usize) -> Option<Rect> {
        Some(clear_button(ui)).filter(|r| r.contains(x, y))
    }

    fn press(&mut self, _: &mut Ui, _: Rect) {
        self.len = 0;
    }

    fn drag(&mut self, ui: &mut Ui, phase: Phase, x: usize, y: usize) {
        if self.len < MAX_POINTS {
            self.points[self.len] = (x as u16, y as u16, phase != Phase::Down);
            if let Some(changed) = self.segment(ui, self.len) {
                ui.show(changed);
            }
            self.len += 1;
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
    // Too large for the 16 KiB stack.
    let Ok(memory) = map(size_of::<Paint>().div_ceil(4096)) else {
        return 5;
    };
    // SAFETY: freshly mapped zeroed pages, which are a valid empty `Paint`.
    let paint = unsafe { &mut *(memory as *mut Paint) };
    ui::run(&mut screen, paint, false);
    0
}

entry!(main);

#[cfg(not(target_os = "none"))]
fn main() {}
