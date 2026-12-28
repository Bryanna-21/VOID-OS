//! Change how the system behaves. It is given the settings file and the screen, nothing
//! else. The launcher applies the file when this app ends.
#![cfg_attr(target_os = "none", no_std, no_main)]
use libos::gfx::Rect;
use libos::settings::{SIZE, Settings, zone_name};
use libos::ui::{self, Screen, TOP, Text, Ui};
use libos::*;

/// The time zone moves by this many minutes.
const STEP: i32 = 30;

struct App {
    file: usize,
    settings: Settings,
    failed: bool,
}

fn button(ui: &Ui, i: usize) -> Rect {
    let w = (ui.width - 60) / 2;
    match i {
        // Zone earlier, zone later, hour style.
        0 | 1 => Rect {
            x: 20 + i * (w + 20),
            y: TOP + 90,
            w,
            h: 56,
        },
        _ => Rect {
            x: 20,
            y: TOP + 210,
            w: ui.width - 40,
            h: 56,
        },
    }
}

impl App {
    /// Saved at once, so that nothing is lost if this app is closed by force.
    fn save(&mut self) {
        let mut out = [0u8; SIZE];
        let n = self.settings.write(&mut out);
        seek(self.file, 0);
        // The file is padded with blank lines, so no part of a longer old one remains.
        out[n..].fill(b'\n');
        self.failed = fwrite(self.file, &out) != SIZE as isize;
        if !self.failed {
            println!(
                "settings: saved zone={} hours={}",
                self.settings.zone, self.settings.hours
            );
        }
    }
}

impl Screen for App {
    fn title(&self) -> &'static [u8] {
        b"SETTINGS"
    }

    fn draw(&mut self, ui: &mut Ui) {
        let s = self.settings;
        ui.line(0, ui::ACCENT, b"TIME ZONE");
        ui.line(1, ui::WHITE, zone_name(s.zone).get());
        ui.button(button(ui, 0), ui::PANEL, b"EARLIER", 2);
        ui.button(button(ui, 1), ui::PANEL, b"LATER", 2);
        ui.line(5, ui::ACCENT, b"CLOCK STYLE");
        let style = Text::of(format_args!("{}-HOUR", s.hours));
        ui.button(button(ui, 2), ui::PANEL, style.get(), 2);
        let now = Time {
            zone: s.zone,
            hours: s.hours,
            ..time()
        };
        if now.utc != 0 {
            let clock = ui::clock_text(now);
            let clock = core::str::from_utf8(clock.get()).unwrap_or("");
            let line = Text::of(format_args!("NOW {clock}"));
            ui.line(9, ui::WHITE, line.get());
        }
        if self.failed {
            ui.line(11, ui::WHITE, b"COULD NOT SAVE");
        }
    }

    fn button_at(&self, ui: &Ui, x: usize, y: usize) -> Option<Rect> {
        (0..3).map(|i| button(ui, i)).find(|r| r.contains(x, y))
    }

    fn press(&mut self, ui: &mut Ui, pressed: Rect) {
        let s = &mut self.settings;
        if pressed == button(ui, 0) {
            s.zone = (s.zone - STEP).max(ZONE_MIN);
        } else if pressed == button(ui, 1) {
            s.zone = (s.zone + STEP).min(ZONE_MAX);
        } else {
            s.hours = 36 - s.hours;
        }
        self.save();
    }

    fn tick(&mut self, ui: &mut Ui) {
        ui.repaint(self);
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
        settings: Settings::load(file),
        failed: false,
    };
    ui::run(&mut screen, &mut app, false);
    usize::from(app.failed)
}

entry!(main);

#[cfg(not(target_os = "none"))]
fn main() {}
