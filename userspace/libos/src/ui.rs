//! What every screen program shares: the status bar, the HOME button, buttons that act
//! when the finger lifts, and how the launcher hands an app its permissions.
use crate::gfx::{CELL, Canvas, Rect};
use crate::touch::{Phase, Touch};
use crate::*;

pub const BACKGROUND: u32 = 0x0010_1626;
pub const BAR: u32 = 0x0005_0810;
pub const PANEL: u32 = 0x0022_2c45;
pub const PRESSED: u32 = 0x004a_5a8a;
pub const WHITE: u32 = 0x00f0_f4ff;
pub const GREY: u32 = 0x008a_94ad;
pub const ACCENT: u32 = 0x007c_5cff;

pub const TOP: usize = 44;
pub const BOTTOM: usize = 72;

/// Holding HOME this long (in ticks) leaves at once, without waiting for the finger to
/// lift.
pub const HOLD_HOME: usize = 100;
/// Holding HOME this long makes the launcher stop an app that has not left by itself.
pub const HOLD_CLOSE: usize = 200;

/// A short line of text assembled without allocation.
#[derive(Clone, Copy)]
pub struct Text {
    buf: [u8; 64],
    len: usize,
}
impl Text {
    pub fn of(args: core::fmt::Arguments) -> Text {
        let mut t = Text {
            buf: [0; 64],
            len: 0,
        };
        let _ = core::fmt::Write::write_fmt(&mut t, args);
        t
    }
    pub fn get(&self) -> &[u8] {
        &self.buf[..self.len]
    }
    /// Empty if the text was cut in the middle of a character.
    pub fn as_str(&self) -> &str {
        core::str::from_utf8(self.get()).unwrap_or("")
    }
}
impl core::fmt::Write for Text {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        for &b in s.as_bytes().iter().take(self.buf.len() - self.len) {
            self.buf[self.len] = b;
            self.len += 1;
        }
        Ok(())
    }
}

/// "14:05:09", or "2:05:09 PM" in the 12-hour style.
pub fn clock_text(now: Time) -> Text {
    let t = crate::calendar::date_time(now.local());
    if now.hours == 12 {
        let half = if t.hour < 12 { "AM" } else { "PM" };
        let hour = (t.hour + 11) % 12 + 1;
        Text::of(format_args!(
            "{hour}:{:02}:{:02} {half}",
            t.minute, t.second
        ))
    } else {
        Text::of(format_args!(
            "{:02}:{:02}:{:02}",
            t.hour, t.minute, t.second
        ))
    }
}

pub struct Ui {
    pub canvas: Canvas<'static>,
    display: usize,
    pub width: usize,
    pub height: usize,
}

impl Ui {
    /// Take over the screen through `display`.
    pub fn open(display: usize) -> Option<Ui> {
        let (width, height) = screen_size(display)?;
        if width < 320 || height < 480 {
            return None;
        }
        let memory = map((width * height * 4).div_ceil(4096)).ok()?;
        // SAFETY: freshly mapped, page aligned, large enough, never unmapped and used
        // only through this `Canvas`.
        let buffer = unsafe { core::slice::from_raw_parts_mut(memory as *mut u32, width * height) };
        Some(Ui {
            canvas: Canvas::new(buffer, width, height)?,
            display,
            width,
            height,
        })
    }

    pub fn show(&self, r: Rect) {
        blit(self.display, self.canvas.pixels().as_ptr(), r);
    }

    pub fn show_all(&self) {
        self.show(self.whole());
    }

    pub fn whole(&self) -> Rect {
        Rect {
            x: 0,
            y: 0,
            w: self.width,
            h: self.height,
        }
    }

    /// Redraw only the space between the bars, and show it.
    pub fn repaint(&mut self, screen: &mut impl Screen) {
        let body = self.body();
        self.canvas.rect(body.x, body.y, body.w, body.h, BACKGROUND);
        screen.draw(self);
        self.show(body);
    }

    /// Everything between the status bar and the HOME button.
    pub fn body(&self) -> Rect {
        Rect {
            x: 0,
            y: TOP,
            w: self.width,
            h: self.height - TOP - BOTTOM,
        }
    }

    pub fn home_button(&self) -> Rect {
        Rect {
            x: self.width / 4,
            y: self.height - BOTTOM + 12,
            w: self.width / 2,
            h: BOTTOM - 24,
        }
    }

    pub fn button(&mut self, r: Rect, fill: u32, label: &[u8], scale: usize) {
        self.canvas.rect(r.x, r.y, r.w, r.h, fill);
        self.canvas.label(r, scale, WHITE, label);
    }

    pub fn line(&mut self, row: usize, colour: u32, text: &[u8]) {
        let fits = (self.width - 40) / (CELL * 2);
        let shown = &text[..text.len().min(fits)];
        self.canvas.text(20, TOP + 24 + row * 30, 2, colour, shown);
    }

    fn status(&mut self, title: &[u8]) {
        self.canvas.rect(0, 0, self.width, TOP, BAR);
        self.canvas.text(12, 15, 2, WHITE, title);
        let now = time();
        let up = if now.utc == 0 {
            let s = ticks() / 100;
            Text::of(format_args!("UP {:02}:{:02}", s / 60, s % 60))
        } else {
            clock_text(now)
        };
        let x = self.width.saturating_sub(12 + up.get().len() * CELL * 2);
        self.canvas.text(x, 15, 2, GREY, up.get());
    }
}

pub trait Screen {
    fn title(&self) -> &'static [u8];
    /// Draw the body. The bars and the background are already there.
    fn draw(&mut self, ui: &mut Ui);
    /// The button under a point, if any.
    fn button_at(&self, _ui: &Ui, _x: usize, _y: usize) -> Option<Rect> {
        None
    }
    /// A button was pressed and released.
    fn press(&mut self, _ui: &mut Ui, _button: Rect) {}
    /// A finger that did not start on a button.
    fn drag(&mut self, _ui: &mut Ui, _phase: Phase, _x: usize, _y: usize) {}
    /// HOME was pressed: the program is about to end.
    fn close(&mut self) {}
    /// Called once a second, for screens that show something that changes by itself.
    fn tick(&mut self, _ui: &mut Ui) {}
}

fn redraw(ui: &mut Ui, screen: &mut impl Screen) {
    let whole = ui.whole();
    ui.canvas.rect(0, 0, whole.w, whole.h, BACKGROUND);
    ui.status(screen.title());
    ui.canvas.rect(0, whole.h - BOTTOM, whole.w, BOTTOM, BAR);
    let home = ui.home_button();
    ui.button(home, PANEL, b"HOME", 2);
    screen.draw(ui);
    ui.show_all();
}

/// Show `screen` and feed it touches. Returns when HOME is pressed, unless this is the
/// home screen itself.
pub fn run(ui: &mut Ui, screen: &mut impl Screen, is_home: bool) {
    redraw(ui, screen);
    let mut held: Option<Rect> = None;
    // Since when HOME has been held down.
    let mut home_since: Option<usize> = None;
    let mut second = ticks() / 100;
    loop {
        while let Some(Touch { phase, x, y }) = next_touch(ui.display) {
            let (x, y) = (x as usize, y as usize);
            if phase == Phase::Up {
                home_since = None;
            }
            match phase {
                Phase::Down => {
                    let home = ui.home_button();
                    home_since = home.contains(x, y).then(ticks);
                    held = if home.contains(x, y) {
                        Some(home)
                    } else {
                        screen.button_at(ui, x, y)
                    };
                    match held {
                        Some(r) => {
                            ui.canvas.rect(r.x, r.y, r.w, 4, WHITE);
                            ui.show(Rect { h: 4, ..r });
                        }
                        None => screen.drag(ui, phase, x, y),
                    }
                }
                Phase::Move => {
                    if !ui.home_button().contains(x, y) {
                        home_since = None;
                    }
                    if held.is_none() {
                        screen.drag(ui, phase, x, y);
                    }
                }
                Phase::Up => match held.take() {
                    Some(r) => {
                        if r.contains(x, y) {
                            if r == ui.home_button() {
                                if !is_home {
                                    screen.close();
                                    return;
                                }
                            } else {
                                screen.press(ui, r);
                            }
                        }
                        redraw(ui, screen);
                    }
                    None => screen.drag(ui, phase, x, y),
                },
            }
        }
        if !is_home && home_since.is_some_and(|since| ticks() - since >= HOLD_HOME) {
            screen.close();
            return;
        }
        if ticks() / 100 != second {
            second = ticks() / 100;
            ui.status(screen.title());
            ui.show(Rect {
                x: 0,
                y: 0,
                w: ui.width,
                h: TOP,
            });
            if held.is_none() {
                screen.tick(ui);
            }
        }
        sleep(2);
    }
}

/// Draw the on-screen keyboard in `area`.
pub fn keyboard(ui: &mut Ui, area: Rect, shift: crate::edit::Shift) {
    use crate::edit::{self, Shift};
    for i in 0..edit::KEYS {
        let (k, r) = edit::key(area, i, shift);
        let one = [k];
        let label: &[u8] = match k {
            edit::SHIFT if shift == Shift::Locked => b"CAPS",
            edit::SHIFT => b"SHIFT",
            edit::SPACE => b"SPACE",
            edit::ENTER => b"ENTER",
            edit::DELETE => b"DEL",
            _ => &one,
        };
        let lit = k == edit::SHIFT && shift != Shift::Off;
        ui.button(r, if lit { ACCENT } else { PANEL }, label, 2);
    }
}

/// The key under a button, if the button is one of the keyboard's.
pub fn key_of(area: Rect, button: Rect, shift: crate::edit::Shift) -> Option<u8> {
    (0..crate::edit::KEYS)
        .map(|i| crate::edit::key(area, i, shift))
        .find(|k| k.1 == button)
        .map(|k| k.0)
}

/// The keyboard key under a point, if any.
pub fn key_at(area: Rect, x: usize, y: usize, shift: crate::edit::Shift) -> Option<Rect> {
    (0..crate::edit::KEYS)
        .map(|i| crate::edit::key(area, i, shift).1)
        .find(|r| r.contains(x, y))
}

/// The bottom part of the screen, where the keyboard goes.
pub fn keyboard_area(ui: &Ui) -> Rect {
    let body = ui.body();
    let h = body.h * 9 / 20;
    Rect {
        y: body.y + body.h - h,
        h,
        ..body
    }
}

/// A labelled box showing what has been typed; `on` marks the one the keyboard types in.
/// Long text wraps.
pub fn field(ui: &mut Ui, r: Rect, name: &[u8], text: &[u8], on: bool) {
    ui.canvas
        .rect(r.x, r.y, r.w, r.h, if on { PRESSED } else { PANEL });
    ui.canvas.text(r.x + 8, r.y + 6, 1, GREY, name);
    let columns = (r.w.saturating_sub(16) / (CELL * 2)).max(1);
    let rows = (r.h.saturating_sub(22) / 20).max(1);
    let skip = text.len().div_ceil(columns).saturating_sub(rows);
    for (i, line) in text.chunks(columns).skip(skip).take(rows).enumerate() {
        ui.canvas.text(r.x + 8, r.y + 20 + i * 20, 2, WHITE, line);
    }
}
