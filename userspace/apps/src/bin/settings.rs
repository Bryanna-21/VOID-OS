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
    /// The shift the system was using when this app started.
    applied: i32,
    /// Showing the page that sets the date and time.
    setting_time: bool,
    failed: bool,
}

/// The steps the date and time move by: a day, an hour and a minute, back and forward.
const MOVES: [(&str, i32); 6] = [
    ("- DAY", -86_400),
    ("- HOUR", -3600),
    ("- MIN", -60),
    ("+ DAY", 86_400),
    ("+ HOUR", 3600),
    ("+ MIN", 60),
];

/// Buttons of the date and time page: the six moves, then USE DEVICE CLOCK, then BACK.
fn time_button(ui: &Ui, i: usize) -> Rect {
    let w = (ui.width - 80) / 3;
    match i {
        0..6 => Rect {
            x: 20 + (i % 3) * (w + 20),
            y: TOP + 80 + (i / 3) * 62,
            w,
            h: 52,
        },
        _ => Rect {
            x: 20,
            y: TOP + 214 + (i - 6) * 62,
            w: ui.width - 40,
            h: 52,
        },
    }
}

fn button(ui: &Ui, i: usize) -> Rect {
    let w = (ui.width - 60) / 2;
    match i {
        // Zone earlier, zone later, hour style, set date and time.
        0 | 1 => Rect {
            x: 20 + i * (w + 20),
            y: TOP + 90,
            w,
            h: 56,
        },
        _ => Rect {
            x: 20,
            y: TOP + 210 + (i - 2) * 110,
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
                "settings: saved zone={} hours={} shift={}",
                self.settings.zone, self.settings.hours, self.settings.shift
            );
        }
    }

    /// The time as it will be shown once these settings apply.
    fn preview(&self) -> Time {
        let now = time();
        let utc = if now.utc == 0 {
            0
        } else {
            now.utc
                .saturating_add_signed(self.settings.shift.saturating_sub(self.applied))
        };
        Time {
            utc,
            zone: self.settings.zone,
            hours: self.settings.hours,
        }
    }

    fn draw_time_page(&mut self, ui: &mut Ui) {
        let now = self.preview();
        if now.utc == 0 {
            ui.line(0, ui::WHITE, b"THIS MACHINE HAS NO CLOCK");
        } else {
            let t = libos::calendar::date_time(now.local());
            let date = Text::of(format_args!("{}-{:02}-{:02}", t.year, t.month, t.day));
            ui.line(0, ui::WHITE, date.get());
            ui.line(1, ui::WHITE, ui::clock_text(now).get());
        }
        for (i, (label, _)) in MOVES.iter().enumerate() {
            ui.button(time_button(ui, i), ui::PANEL, label.as_bytes(), 2);
        }
        ui.button(time_button(ui, 6), ui::PANEL, b"USE DEVICE CLOCK", 2);
        ui.button(time_button(ui, 7), ui::PANEL, b"BACK", 2);
    }
}

impl Screen for App {
    fn title(&self) -> &'static [u8] {
        b"SETTINGS"
    }

    fn draw(&mut self, ui: &mut Ui) {
        if self.setting_time {
            self.draw_time_page(ui);
            if self.failed {
                ui.line(13, ui::WHITE, b"COULD NOT SAVE");
            }
            return;
        }
        let s = self.settings;
        ui.line(0, ui::ACCENT, b"TIME ZONE");
        ui.line(1, ui::WHITE, zone_name(s.zone).get());
        ui.button(button(ui, 0), ui::PANEL, b"EARLIER", 2);
        ui.button(button(ui, 1), ui::PANEL, b"LATER", 2);
        ui.line(5, ui::ACCENT, b"CLOCK STYLE");
        let style = Text::of(format_args!("{}-HOUR", s.hours));
        ui.button(button(ui, 2), ui::PANEL, style.get(), 2);
        let now = self.preview();
        if now.utc != 0 {
            let clock = ui::clock_text(now);
            let clock = core::str::from_utf8(clock.get()).unwrap_or("");
            let line = Text::of(format_args!("NOW {clock}"));
            ui.line(9, ui::WHITE, line.get());
        }
        ui.button(button(ui, 3), ui::PANEL, b"SET DATE AND TIME", 2);
        if self.failed {
            ui.line(13, ui::WHITE, b"COULD NOT SAVE");
        }
    }

    fn button_at(&self, ui: &Ui, x: usize, y: usize) -> Option<Rect> {
        if self.setting_time {
            (0..8)
                .map(|i| time_button(ui, i))
                .find(|r| r.contains(x, y))
        } else {
            (0..4).map(|i| button(ui, i)).find(|r| r.contains(x, y))
        }
    }

    fn press(&mut self, ui: &mut Ui, pressed: Rect) {
        let s = &mut self.settings;
        if self.setting_time {
            let Some(i) = (0..8).find(|&i| time_button(ui, i) == pressed) else {
                return;
            };
            match i {
                0..6 => s.shift = s.shift.saturating_add(MOVES[i].1),
                6 => s.shift = 0,
                _ => {
                    self.setting_time = false;
                    return;
                }
            }
            self.save();
            return;
        }
        if pressed == button(ui, 3) {
            self.setting_time = true;
            return;
        }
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
    let settings = Settings::load(file);
    let mut app = App {
        file,
        settings,
        applied: settings.shift,
        setting_time: false,
        failed: false,
    };
    ui::run(&mut screen, &mut app, false);
    usize::from(app.failed)
}

entry!(main);

#[cfg(not(target_os = "none"))]
fn main() {}
