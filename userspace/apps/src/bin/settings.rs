//! Change how the system behaves. It is given the settings file, and the screen with the
//! right to change the screen lock's PIN. The launcher applies the file when this app ends.
#![cfg_attr(target_os = "none", no_std, no_main)]
use libos::gfx::Rect;
use libos::pinpad::{self, Pin};
use libos::settings::{SIZE, Settings, zone_name};
use libos::ui::{self, Screen, TOP, Text, Ui};
use libos::*;

/// The time zone moves by this many minutes.
const STEP: i32 = 30;

/// Where the screen lock's page is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    Menu,
    /// Typing the present PIN, to change it or to remove it.
    Present {
        remove: bool,
    },
    New,
    Again,
}

#[derive(Clone, Copy)]
struct LockPage {
    step: Step,
    /// What is being typed.
    pin: Pin,
    present: Pin,
    new: Pin,
    message: &'static [u8],
}

impl LockPage {
    fn at(step: Step, message: &'static [u8]) -> LockPage {
        LockPage {
            step,
            pin: Pin::default(),
            present: Pin::default(),
            new: Pin::default(),
            message,
        }
    }
}

/// The buttons of the screen lock's menu.
fn lock_item(ui: &Ui, i: usize) -> Rect {
    Rect {
        x: 20,
        y: TOP + 90 + i * 70,
        w: ui.width - 40,
        h: 56,
    }
}

/// On the first page, the way to the screen lock.
fn lock_pin_button(ui: &Ui) -> Rect {
    Rect {
        x: ui.width - 180,
        y: TOP + 8,
        w: 160,
        h: 44,
    }
}

/// The pages about the whole system.
#[derive(Clone, Copy)]
enum SystemPage {
    /// UPDATE and ERASE EVERYTHING, and how the last update went.
    Menu(&'static str),
    /// About to erase: asking for a yes, or for the PIN.
    Erase(Pin, &'static [u8]),
}

/// On the first page, the way to those.
fn system_button(ui: &Ui) -> Rect {
    Rect {
        x: 20,
        y: TOP + 520,
        w: ui.width - 40,
        h: 56,
    }
}

struct App {
    system: Option<SystemPage>,
    display: usize,
    lock: Option<LockPage>,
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

impl App {
    /// The menu's buttons: what each says and where it leads (`None` is BACK).
    fn lock_menu(&self) -> &'static [(&'static str, Option<Step>)] {
        if pin_status(self.display) == 0 {
            &[("SET PIN", Some(Step::New)), ("BACK", None)]
        } else {
            &[
                ("CHANGE PIN", Some(Step::Present { remove: false })),
                ("REMOVE PIN", Some(Step::Present { remove: true })),
                ("BACK", None),
            ]
        }
    }

    fn draw_lock_page(&mut self, ui: &mut Ui, page: LockPage) {
        let prompt: &[u8] = match page.step {
            Step::Menu => {
                let set = pin_status(self.display) != 0;
                ui.line(0, ui::ACCENT, b"SCREEN LOCK");
                ui.line(1, ui::WHITE, if set { b"A PIN IS SET" } else { b"NO PIN" });
                for (i, (label, _)) in self.lock_menu().iter().enumerate() {
                    ui.button(lock_item(ui, i), ui::PANEL, label.as_bytes(), 2);
                }
                ui.line(10, ui::ACCENT, page.message);
                return;
            }
            Step::Present { .. } => b"PRESENT PIN",
            Step::New => b"NEW PIN, 4 TO 8 DIGITS",
            Step::Again => b"NEW PIN AGAIN",
        };
        pinpad::draw(ui, prompt, page.message, &page.pin);
        ui.button(pinpad::below(ui), ui::PANEL, b"CANCEL", 2);
    }

    fn lock_button_at(&self, ui: &Ui, page: LockPage, x: usize, y: usize) -> Option<Rect> {
        if page.step == Step::Menu {
            return (0..self.lock_menu().len())
                .map(|i| lock_item(ui, i))
                .find(|r| r.contains(x, y));
        }
        if pinpad::below(ui).contains(x, y) {
            return Some(pinpad::below(ui));
        }
        pinpad::key_at(ui, x, y).map(|i| pinpad::key(ui, i))
    }

    fn lock_press(&mut self, ui: &Ui, mut page: LockPage, pressed: Rect) {
        if page.step == Step::Menu {
            let menu = self.lock_menu();
            let Some(i) = (0..menu.len()).find(|&i| lock_item(ui, i) == pressed) else {
                return;
            };
            self.lock = menu[i].1.map(|step| LockPage::at(step, b""));
            return;
        }
        if pressed == pinpad::below(ui) {
            self.lock = Some(LockPage::at(Step::Menu, b""));
            return;
        }
        let Some(i) = pinpad::key_of(ui, pressed) else {
            return;
        };
        if !page.pin.tap(i) {
            self.lock = Some(page);
            return;
        }
        let typed = page.pin;
        page.pin.clear();
        self.lock = Some(match page.step {
            Step::Menu => page,
            Step::Present { remove } => match pin_check(self.display, typed.get()) {
                0 if remove => self.save_pin(typed.get(), b"", b"PIN REMOVED"),
                0 => LockPage {
                    step: Step::New,
                    present: typed,
                    message: b"",
                    ..page
                },
                E_PERM => LockPage {
                    message: b"WRONG PIN",
                    ..page
                },
                E_AGAIN => LockPage {
                    message: b"TOO MANY TRIES: WAIT",
                    ..page
                },
                _ => LockPage::at(Step::Menu, b"COULD NOT CHECK"),
            },
            Step::New => LockPage {
                step: Step::Again,
                new: typed,
                message: b"",
                ..page
            },
            Step::Again if typed.get() == page.new.get() => {
                self.save_pin(page.present.get(), typed.get(), b"PIN SET")
            }
            Step::Again => LockPage {
                step: Step::New,
                message: b"THE TWO PINS DIFFER",
                ..page
            },
        });
    }

    /// Back to the menu, saying how it went.
    fn save_pin(&mut self, present: &[u8], new: &[u8], done: &'static [u8]) -> LockPage {
        if pin_set(self.display, present, new) != 0 {
            return LockPage::at(Step::Menu, b"COULD NOT SAVE");
        }
        println!(
            "settings: PIN {}",
            if new.is_empty() { "removed" } else { "set" }
        );
        LockPage::at(Step::Menu, done)
    }
}

impl App {
    fn draw_system_page(&mut self, ui: &mut Ui, page: SystemPage) {
        match page {
            SystemPage::Menu(said) => {
                ui.line(0, ui::ACCENT, b"SYSTEM");
                let items: [&[u8]; 3] = [b"INSTALL UPDATE", b"ERASE EVERYTHING", b"BACK"];
                for (i, label) in items.into_iter().enumerate() {
                    ui.button(lock_item(ui, i), ui::PANEL, label, 2);
                }
                ui.line(10, ui::WHITE, said.as_bytes());
            }
            SystemPage::Erase(pin, said) if pin_status(self.display) != 0 => {
                pinpad::draw(ui, b"PIN TO ERASE ALL", said, &pin);
                ui.button(pinpad::below(ui), ui::PANEL, b"CANCEL", 2);
            }
            SystemPage::Erase(_, said) => {
                ui.line(0, ui::ACCENT, b"ERASE EVERYTHING?");
                ui.line(2, ui::WHITE, b"FILES, CONTACTS, APPS");
                ui.line(3, ui::WHITE, b"AND SETTINGS WILL GO.");
                ui.line(4, ui::WHITE, b"THERE IS NO UNDO.");
                ui.line(6, ui::WHITE, said);
                ui.button(lock_item(ui, 2), 0x00b9_1c1c, b"YES, ERASE", 2);
                ui.button(pinpad::below(ui), ui::PANEL, b"CANCEL", 2);
            }
        }
    }

    fn system_button_at(&self, ui: &Ui, page: SystemPage, x: usize, y: usize) -> Option<Rect> {
        match page {
            SystemPage::Menu(_) => (0..3).map(|i| lock_item(ui, i)).find(|r| r.contains(x, y)),
            SystemPage::Erase(..) if pinpad::below(ui).contains(x, y) => Some(pinpad::below(ui)),
            SystemPage::Erase(..) if pin_status(self.display) != 0 => {
                pinpad::key_at(ui, x, y).map(|i| pinpad::key(ui, i))
            }
            SystemPage::Erase(..) => Some(lock_item(ui, 2)).filter(|r| r.contains(x, y)),
        }
    }

    fn system_press(&mut self, ui: &Ui, page: SystemPage, pressed: Rect) {
        match page {
            SystemPage::Menu(_) => {
                if pressed == lock_item(ui, 0) {
                    let said = describe_update(install_update(self.display));
                    println!("settings: update: {said}");
                    self.system = Some(SystemPage::Menu(said));
                } else if pressed == lock_item(ui, 1) {
                    self.system = Some(SystemPage::Erase(Pin::default(), b""));
                } else {
                    self.system = None;
                }
            }
            SystemPage::Erase(mut pin, _) => {
                if pressed == pinpad::below(ui) {
                    self.system = Some(SystemPage::Menu(""));
                    return;
                }
                let typed = if pin_status(self.display) == 0 {
                    pin
                } else {
                    let Some(i) = pinpad::key_of(ui, pressed) else {
                        return;
                    };
                    if !pin.tap(i) {
                        self.system = Some(SystemPage::Erase(pin, b""));
                        return;
                    }
                    pin
                };
                // Returns only if it was refused.
                let said: &[u8] = match erase(self.display, typed.get()) {
                    E_PERM => b"WRONG PIN",
                    E_AGAIN => b"TOO MANY TRIES: WAIT",
                    _ => b"COULD NOT ERASE",
                };
                self.system = Some(SystemPage::Erase(Pin::default(), said));
            }
        }
    }
}

impl Screen for App {
    fn title(&self) -> &'static [u8] {
        b"SETTINGS"
    }

    fn draw(&mut self, ui: &mut Ui) {
        if let Some(page) = self.system {
            self.draw_system_page(ui, page);
            return;
        }
        if let Some(page) = self.lock {
            self.draw_lock_page(ui, page);
            return;
        }
        if self.setting_time {
            self.draw_time_page(ui);
            if self.failed {
                ui.line(13, ui::WHITE, b"COULD NOT SAVE");
            }
            return;
        }
        let s = self.settings;
        ui.button(lock_pin_button(ui), ui::PANEL, b"LOCK PIN", 2);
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
        ui.button(system_button(ui), ui::PANEL, b"UPDATE OR ERASE", 2);
        if self.failed {
            ui.line(13, ui::WHITE, b"COULD NOT SAVE");
        }
    }

    fn button_at(&self, ui: &Ui, x: usize, y: usize) -> Option<Rect> {
        if let Some(page) = self.system {
            return self.system_button_at(ui, page, x, y);
        }
        if let Some(page) = self.lock {
            return self.lock_button_at(ui, page, x, y);
        }
        if self.setting_time {
            (0..8)
                .map(|i| time_button(ui, i))
                .find(|r| r.contains(x, y))
        } else {
            (0..4)
                .map(|i| button(ui, i))
                .chain([lock_pin_button(ui), system_button(ui)])
                .find(|r| r.contains(x, y))
        }
    }

    fn press(&mut self, ui: &mut Ui, pressed: Rect) {
        if let Some(page) = self.system {
            self.system_press(ui, page, pressed);
            return;
        }
        if !self.setting_time && pressed == system_button(ui) {
            self.system = Some(SystemPage::Menu(""));
            return;
        }
        if let Some(page) = self.lock {
            self.lock_press(ui, page, pressed);
            return;
        }
        if !self.setting_time && pressed == lock_pin_button(ui) {
            self.lock = Some(LockPage::at(Step::Menu, b""));
            return;
        }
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
        display,
        system: None,
        lock: None,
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
