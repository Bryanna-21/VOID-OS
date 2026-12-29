//! What the machine is doing: running programs and the system log, with restart and power
//! off. It is given the screen, the right to see the system, and the log to read.
#![cfg_attr(target_os = "none", no_std, no_main)]
use libos::gfx::{CELL, Rect};
use libos::ui::{self, Screen, TOP, Text, Ui};
use libos::*;

/// Space between rows of the lists.
const ROW: usize = 24;

struct App {
    display: usize,
    log: usize,
    showing_log: bool,
    /// The power button waiting for its second tap.
    sure: Option<usize>,
}

fn tab(ui: &Ui, i: usize) -> Rect {
    let w = (ui.width - 60) / 2;
    Rect {
        x: 20 + i * (w + 20),
        y: TOP + 6,
        w,
        h: 40,
    }
}

/// RESTART, then POWER OFF.
fn power_button(ui: &Ui, i: usize) -> Rect {
    let body = ui.body();
    let w = (ui.width - 60) / 2;
    Rect {
        x: 20 + i * (w + 20),
        y: body.y + body.h - 66,
        w,
        h: 52,
    }
}

/// Rows of text that fit between the tabs and the power buttons.
fn rows(ui: &Ui) -> usize {
    (ui.body().h - 62 - 80) / ROW
}

fn small(ui: &mut Ui, row: usize, colour: u32, text: &[u8]) {
    let fits = (ui.width - 40) / (CELL * 2);
    let shown = &text[..text.len().min(fits)];
    ui.canvas.text(20, TOP + 62 + row * ROW, 2, colour, shown);
}

impl App {
    fn draw_processes(&self, ui: &mut Ui) {
        let free = info(INFO_FREE_PAGES) / 256;
        let memory = Text::of(format_args!("FREE {free} OF {} MB", info(INFO_RAM_MIB)));
        small(ui, 0, ui::WHITE, memory.get());
        small(ui, 2, ui::ACCENT, b"PROGRAM       KIB   CPU S");
        let mut i = 0;
        while i + 3 < rows(ui) {
            let Ok(p) = process(self.display, i) else {
                break;
            };
            let line = Text::of(format_args!(
                "{:<12} {:>5} {:>6}",
                p.name(),
                p.pages * 4,
                p.ticks / 100
            ));
            small(ui, 3 + i, ui::WHITE, line.get());
            i += 1;
        }
    }

    /// The newest lines of the log that fit, oldest first.
    fn draw_log(&self, ui: &mut Ui) {
        let mut buf = [0u8; log::SIZE];
        seek(self.log, 0);
        let got = read(self.log, &mut buf).clamp(0, log::SIZE as isize) as usize;
        let text = &buf[..got];
        let lines = || text.split(|&b| b == b'\n').filter(|l| !l.is_empty());
        // A long line continues on the next row.
        let width = (ui.width - 40) / (CELL * 2);
        let pieces = || lines().flat_map(move |l| l.chunks(width));
        let fit = rows(ui);
        let skip = pieces().count().saturating_sub(fit);
        for (row, piece) in pieces().skip(skip).enumerate() {
            small(ui, row, ui::WHITE, piece);
        }
        if got == 0 {
            small(ui, 0, ui::GREY, b"NOTHING LOGGED YET");
        }
    }
}

impl Screen for App {
    fn title(&self) -> &'static [u8] {
        b"SYSTEM"
    }

    fn draw(&mut self, ui: &mut Ui) {
        for (i, label) in [&b"PROGRAMS"[..], b"LOG"].into_iter().enumerate() {
            let on = self.showing_log == (i == 1);
            ui.button(
                tab(ui, i),
                if on { ui::ACCENT } else { ui::PANEL },
                label,
                2,
            );
        }
        if self.showing_log {
            self.draw_log(ui);
        } else {
            self.draw_processes(ui);
        }
        for (i, label) in [&b"RESTART"[..], b"POWER OFF"].into_iter().enumerate() {
            let (colour, label) = if self.sure == Some(i) {
                (0x0080_2030, &b"TAP AGAIN"[..])
            } else {
                (ui::PANEL, label)
            };
            ui.button(power_button(ui, i), colour, label, 2);
        }
    }

    fn button_at(&self, ui: &Ui, x: usize, y: usize) -> Option<Rect> {
        (0..2)
            .flat_map(|i| [tab(ui, i), power_button(ui, i)])
            .find(|r| r.contains(x, y))
    }

    fn press(&mut self, ui: &mut Ui, pressed: Rect) {
        let sure = self.sure.take();
        for i in 0..2 {
            if pressed == tab(ui, i) {
                self.showing_log = i == 1;
                println!(
                    "system: showing {}",
                    if i == 1 { "the log" } else { "programs" }
                );
            } else if pressed == power_button(ui, i) {
                if sure != Some(i) {
                    self.sure = Some(i);
                } else {
                    let what = [POWER_RESTART, POWER_OFF][i];
                    let refused = power(self.display, what);
                    println!("system: FAIL power refused with {refused}");
                }
            }
        }
    }

    fn tick(&mut self, ui: &mut Ui) {
        ui.repaint(self);
    }
}

fn main(count: usize) -> usize {
    let Some([display, log]) = grants(count) else {
        return 2;
    };
    let Some(mut screen) = Ui::open(display) else {
        return 3;
    };
    let mut app = App {
        display,
        log,
        showing_log: false,
        sure: None,
    };
    ui::run(&mut screen, &mut app, false);
    0
}

entry!(main);

#[cfg(not(target_os = "none"))]
fn main() {}
