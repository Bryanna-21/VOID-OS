//! A die. It is not built into the launcher: it is shipped as a package to be installed.
//! It keeps the number of rolls in the one file it is given.
#![cfg_attr(target_os = "none", no_std, no_main)]
use libos::gfx::Rect;
use libos::ui::{self, Screen, TOP, Text, Ui};
use libos::*;

struct App {
    file: usize,
    face: usize,
    rolls: u32,
    seed: u32,
}

fn button(ui: &Ui) -> Rect {
    Rect {
        x: 20,
        y: TOP + 320,
        w: ui.width - 40,
        h: 56,
    }
}

impl App {
    fn load(&mut self) {
        let mut buf = [0u8; 16];
        seek(self.file, 0);
        let got = read(self.file, &mut buf).clamp(0, buf.len() as isize) as usize;
        self.rolls = core::str::from_utf8(&buf[..got])
            .ok()
            .and_then(|s| s.trim().parse().ok())
            .unwrap_or(0);
    }

    /// The count only grows, so writing over the old one never leaves digits behind.
    fn save(&self) {
        let text = Text::of(format_args!("{}\n", self.rolls));
        seek(self.file, 0);
        fwrite(self.file, text.get());
    }

    fn roll(&mut self) {
        // xorshift, stirred with the time of the tap. For a game, not for secrets.
        self.seed ^= ticks() as u32;
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 17;
        self.seed ^= self.seed << 5;
        self.face = (self.seed % 6) as usize + 1;
        self.rolls = self.rolls.saturating_add(1);
        self.save();
        println!("dice: rolled {} (roll {})", self.face, self.rolls);
    }
}

impl Screen for App {
    fn title(&self) -> &'static [u8] {
        b"DICE"
    }

    fn draw(&mut self, ui: &mut Ui) {
        let side = 160;
        let left = (ui.width - side) / 2;
        let top = TOP + 60;
        ui.canvas.rect(left, top, side, side, ui::WHITE);
        // Spots on a three by three grid, as on a real die.
        const SPOTS: [&[usize]; 6] = [
            &[4],
            &[0, 8],
            &[0, 4, 8],
            &[0, 2, 6, 8],
            &[0, 2, 4, 6, 8],
            &[0, 2, 3, 5, 6, 8],
        ];
        for &spot in SPOTS[self.face - 1] {
            let (x, y) = (left + 22 + (spot % 3) * 46, top + 22 + (spot / 3) * 46);
            ui.canvas.rect(x, y, 24, 24, ui::BAR);
        }
        let count = Text::of(format_args!("ROLLS {}", self.rolls));
        ui.line(8, ui::WHITE, count.get());
        ui.button(button(ui), ui::PANEL, b"ROLL", 3);
    }

    fn button_at(&self, ui: &Ui, x: usize, y: usize) -> Option<Rect> {
        Some(button(ui)).filter(|r| r.contains(x, y))
    }

    fn press(&mut self, _ui: &mut Ui, _pressed: Rect) {
        self.roll();
    }
}

fn main(count: usize) -> usize {
    let Some([display, file]) = grants(count) else {
        return 2;
    };
    let Some(mut screen) = Ui::open(display) else {
        return 3;
    };
    let mut app = App {
        file,
        face: 1,
        rolls: 0,
        seed: 0x9e37_79b9,
    };
    app.load();
    println!("dice: {} rolls so far", app.rolls);
    ui::run(&mut screen, &mut app, false);
    0
}

entry!(main);

#[cfg(not(target_os = "none"))]
fn main() {}
