//! The time, the date and a month calendar. Weeks start on Monday.
#![cfg_attr(target_os = "none", no_std, no_main)]
use libos::calendar::{date_time, days_in_month, weekday};
use libos::gfx::{CELL, Rect};
use libos::settings::zone_name;
use libos::ui::{self, Screen, TOP, Text, Ui};
use libos::*;

const MONTHS: [&str; 12] = [
    "JANUARY",
    "FEBRUARY",
    "MARCH",
    "APRIL",
    "MAY",
    "JUNE",
    "JULY",
    "AUGUST",
    "SEPTEMBER",
    "OCTOBER",
    "NOVEMBER",
    "DECEMBER",
];
const DAYS: [&str; 7] = [
    "MONDAY",
    "TUESDAY",
    "WEDNESDAY",
    "THURSDAY",
    "FRIDAY",
    "SATURDAY",
    "SUNDAY",
];
/// Where the calendar starts, and the height of one of its rows.
const GRID: usize = TOP + 180;
const ROW: usize = 34;

struct Clock {
    /// Months away from the current one.
    offset: i32,
}

/// The year and month `offset` months from `(year, month)`, not before 1970.
fn shift(year: u32, month: u32, offset: i32) -> (u32, u32) {
    let months = (year as i32 * 12 + month as i32 - 1 + offset).max(1970 * 12);
    ((months / 12) as u32, (months % 12) as u32 + 1)
}

fn arrow(ui: &Ui, forward: bool) -> Rect {
    Rect {
        x: if forward { ui.width - 84 } else { 20 },
        y: GRID - 12,
        w: 64,
        h: 40,
    }
}

fn centred(ui: &mut Ui, y: usize, scale: usize, colour: u32, text: &[u8]) {
    let w = (text.len() * CELL * scale).saturating_sub(scale);
    ui.canvas
        .text(ui.width.saturating_sub(w) / 2, y, scale, colour, text);
}

impl Screen for Clock {
    fn title(&self) -> &'static [u8] {
        b"CLOCK"
    }

    fn draw(&mut self, ui: &mut Ui) {
        let now = time();
        if now.utc == 0 {
            centred(ui, TOP + 60, 2, ui::WHITE, b"THIS MACHINE HAS NO CLOCK");
            return;
        }
        let today = date_time(now.local());
        centred(ui, TOP + 30, 4, ui::WHITE, ui::clock_text(now).get());
        let date = Text::of(format_args!(
            "{} {} {} {}",
            DAYS[weekday(today.year, today.month, today.day) as usize],
            today.day,
            MONTHS[today.month as usize - 1],
            today.year
        ));
        centred(ui, TOP + 90, 2, ui::WHITE, date.get());
        centred(ui, TOP + 120, 2, ui::GREY, zone_name(now.zone).get());

        let (year, month) = shift(today.year, today.month, self.offset);
        let title = Text::of(format_args!("{} {year}", MONTHS[month as usize - 1]));
        centred(ui, GRID, 2, ui::ACCENT, title.get());
        ui.button(arrow(ui, false), ui::PANEL, b"<", 2);
        ui.button(arrow(ui, true), ui::PANEL, b">", 2);
        let cell = (ui.width - 20) / 7;
        for (i, day) in DAYS.iter().enumerate() {
            let x = 10 + i * cell + cell / 2 - 11;
            ui.canvas
                .text(x, GRID + ROW + 8, 2, ui::GREY, &day.as_bytes()[..2]);
        }
        let first = weekday(year, month, 1) as usize;
        for d in 1..=days_in_month(year, month) {
            let at = first + d as usize - 1;
            let r = Rect {
                x: 10 + at % 7 * cell + 2,
                y: GRID + ROW * 2 + at / 7 * ROW,
                w: cell - 4,
                h: ROW - 4,
            };
            let is_today = self.offset == 0 && d == today.day;
            if is_today {
                ui.canvas.rect(r.x, r.y, r.w, r.h, ui::ACCENT);
            }
            let number = Text::of(format_args!("{d}"));
            ui.canvas.label(r, 2, ui::WHITE, number.get());
        }
    }

    fn button_at(&self, ui: &Ui, x: usize, y: usize) -> Option<Rect> {
        [arrow(ui, false), arrow(ui, true)]
            .into_iter()
            .find(|r| r.contains(x, y))
    }

    fn press(&mut self, ui: &mut Ui, button: Rect) {
        self.offset += if button == arrow(ui, true) { 1 } else { -1 };
        let today = date_time(time().local());
        let (year, month) = shift(today.year, today.month, self.offset);
        println!("clock: showing {year}-{month:02}");
    }

    fn tick(&mut self, ui: &mut Ui) {
        ui.repaint(self);
    }
}

fn main(count: usize) -> usize {
    let Some([display]) = grants(count) else {
        return 2;
    };
    let Some(mut screen) = Ui::open(display) else {
        return 3;
    };
    let t = date_time(time().local());
    println!(
        "clock: {}-{:02}-{:02} {:02}:{:02}",
        t.year, t.month, t.day, t.hour, t.minute
    );
    ui::run(&mut screen, &mut Clock { offset: 0 }, false);
    0
}

entry!(main);

#[cfg(not(target_os = "none"))]
fn main() {}
