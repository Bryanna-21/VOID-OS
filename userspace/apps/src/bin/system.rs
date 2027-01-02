//! The machine: running programs, installed apps and the system log, with restart and power
//! off. It is given the screen with the right to manage the system, the log to read, and the
//! files to read, to find packages. It cannot change a file itself.
#![cfg_attr(target_os = "none", no_std, no_main)]
use libos::gfx::{CELL, Rect};
use libos::package::{self, Manifest};
use libos::packages;
use libos::ui::{self, Screen, TOP, Text, Ui};
use libos::*;

/// Space between rows of the lists.
const ROW: usize = 24;
/// Most entries on the APPS page: every installed app, and as many package files again.
const LISTED: usize = 8;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Programs,
    Apps,
    Log,
}
const PAGES: [(Page, &str, &str); 3] = [
    (Page::Programs, "PROGRAMS", "programs"),
    (Page::Apps, "APPS", "apps"),
    (Page::Log, "LOG", "the log"),
];

/// An installed app, or a file that could be installed.
#[derive(Clone, Copy)]
struct Entry {
    manifest: Manifest,
    path: [u8; NAME_MAX],
    len: usize,
    installed: bool,
}

impl Entry {
    fn path(&self) -> &str {
        core::str::from_utf8(&self.path[..self.len]).unwrap_or("")
    }
}

/// Installed apps first, then package files.
fn entries(fs: usize) -> [Option<Entry>; LISTED] {
    let mut found = [None; LISTED];
    let mut count = 0;
    for installed in [true, false] {
        packages::each_file(fs, |name| {
            let wanted = if installed {
                name.starts_with(package::DIR) && !name.ends_with(".new")
            } else {
                name.ends_with(".vpk")
            };
            if !wanted || count == LISTED {
                return;
            }
            let Some(manifest) = packages::manifest(fs, name) else {
                return;
            };
            // The system's own apps are neither removed nor installed from here.
            if manifest.is_system() {
                return;
            }
            // A file that would change nothing is not offered.
            let here = |e: &Entry| {
                e.installed
                    && e.manifest.name() == manifest.name()
                    && e.manifest.version >= manifest.version
            };
            if !installed && found.iter().flatten().any(here) {
                return;
            }
            let mut path = [0; NAME_MAX];
            path[..name.len()].copy_from_slice(name.as_bytes());
            found[count] = Some(Entry {
                manifest,
                path,
                len: name.len(),
                installed,
            });
            count += 1;
        });
    }
    found
}

struct App {
    display: usize,
    log: usize,
    fs: usize,
    page: Page,
    entries: [Option<Entry>; LISTED],
    /// The entry asked about, on the APPS page.
    chosen: Option<Entry>,
    /// How the last install or removal went.
    result: Text,
    /// The power button waiting for its second tap.
    sure: Option<usize>,
}

fn tab(ui: &Ui, i: usize) -> Rect {
    let w = (ui.width - 80) / 3;
    Rect {
        x: 20 + i * (w + 20),
        y: TOP + 6,
        w,
        h: 40,
    }
}

/// Row `i` of the APPS page.
fn entry_button(ui: &Ui, i: usize) -> Rect {
    Rect {
        x: 20,
        y: TOP + 60 + i * 52,
        w: ui.width - 40,
        h: 46,
    }
}

/// INSTALL or REMOVE, then CANCEL.
fn answer_button(ui: &Ui, i: usize) -> Rect {
    let w = (ui.width - 60) / 2;
    Rect {
        x: 20 + i * (w + 20),
        y: TOP + 290,
        w,
        h: 52,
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
    fn draw_question(&self, ui: &mut Ui, e: &Entry) {
        let m = &e.manifest;
        let title = Text::of(format_args!("{}  VERSION {}", m.label(), m.version));
        small(ui, 0, ui::WHITE, title.get());
        small(ui, 2, ui::ACCENT, b"BESIDES THE SCREEN IT MAY:");
        let mut row = 3;
        for line in packages::describe_permissions(m.permissions)
            .into_iter()
            .flatten()
        {
            small(ui, row, ui::WHITE, line.as_bytes());
            row += 1;
        }
        if row == 3 {
            small(ui, row, ui::WHITE, b"NOTHING ELSE");
        }
        if !e.installed && info(INFO_SIGNED_APPS) == 0 {
            small(ui, 6, ui::GREY, b"THIS SYSTEM DOES NOT CHECK");
            small(ui, 7, ui::GREY, b"WHO MADE A PACKAGE");
        }
        let yes: &[u8] = if e.installed { b"REMOVE" } else { b"INSTALL" };
        ui.button(answer_button(ui, 0), ui::ACCENT, yes, 2);
        ui.button(answer_button(ui, 1), ui::PANEL, b"CANCEL", 2);
    }

    fn draw_apps(&self, ui: &mut Ui) {
        if let Some(e) = &self.chosen {
            self.draw_question(ui, e);
            return;
        }
        for (i, e) in self.entries.iter().flatten().enumerate() {
            let what = if e.installed { "REMOVE" } else { "INSTALL" };
            let line = Text::of(format_args!(
                "{what} {} V{}",
                e.manifest.label(),
                e.manifest.version
            ));
            ui.button(entry_button(ui, i), ui::PANEL, line.get(), 2);
        }
        if self.entries[0].is_none() {
            small(ui, 0, ui::GREY, b"NO APPS OR PACKAGE FILES");
        }
        // Under the last row.
        ui.canvas.text(
            20,
            TOP + 60 + LISTED * 52 + 4,
            2,
            ui::ACCENT,
            self.result.get(),
        );
    }

    /// Do what was asked about the chosen entry.
    fn carry_out(&mut self) {
        let Some(e) = self.chosen.take() else {
            return;
        };
        let name = e.manifest.name();
        let (verb, done, r) = if e.installed {
            ("remove", "REMOVED", uninstall(self.display, name))
        } else {
            ("install", "INSTALLED", install(self.display, e.path()))
        };
        self.result = if r == 0 {
            println!("system: {verb} {name}: done");
            Text::of(format_args!("{done}"))
        } else {
            println!("system: {verb} {name}: {}", io::describe(r));
            Text::of(format_args!(
                "{}",
                match r {
                    E_PERM => "NOT SIGNED FOR THIS SYSTEM",
                    E_OUTDATED => "A NEWER ONE IS INSTALLED",
                    E_NOSPC => "NO ROOM: REMOVE AN APP",
                    E_EXEC => "DAMAGED OR WRONG PROCESSOR",
                    _ => "THAT DID NOT WORK",
                }
            ))
        };
        self.entries = entries(self.fs);
    }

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
        for (i, (page, label, _)) in PAGES.iter().enumerate() {
            let fill = if self.page == *page {
                ui::ACCENT
            } else {
                ui::PANEL
            };
            ui.button(tab(ui, i), fill, label.as_bytes(), 2);
        }
        match self.page {
            Page::Programs => self.draw_processes(ui),
            Page::Apps => self.draw_apps(ui),
            Page::Log => self.draw_log(ui),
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
        let listed = self.entries.iter().flatten().count();
        let apps = self.page == Page::Apps;
        (0..PAGES.len())
            .map(|i| tab(ui, i))
            .chain((0..2).map(|i| power_button(ui, i)))
            .chain(
                (0..listed)
                    .filter(|_| apps && self.chosen.is_none())
                    .map(|i| entry_button(ui, i)),
            )
            .chain(
                (0..2)
                    .filter(|_| apps && self.chosen.is_some())
                    .map(|i| answer_button(ui, i)),
            )
            .find(|r| r.contains(x, y))
    }

    fn press(&mut self, ui: &mut Ui, pressed: Rect) {
        let sure = self.sure.take();
        for (i, (page, _, name)) in PAGES.iter().enumerate() {
            if pressed == tab(ui, i) {
                self.page = *page;
                self.chosen = None;
                self.result = Text::of(format_args!(""));
                if *page == Page::Apps {
                    self.entries = entries(self.fs);
                }
                println!("system: showing {name}");
                return;
            }
        }
        for i in 0..2 {
            if pressed == power_button(ui, i) {
                if sure != Some(i) {
                    self.sure = Some(i);
                } else {
                    let what = [POWER_RESTART, POWER_OFF][i];
                    let refused = power(self.display, what);
                    println!("system: FAIL power refused with {refused}");
                }
                return;
            }
        }
        if self.page != Page::Apps {
            return;
        }
        if self.chosen.is_some() {
            if pressed == answer_button(ui, 0) {
                self.carry_out();
            } else if pressed == answer_button(ui, 1) {
                self.chosen = None;
            }
        } else if let Some(i) = (0..LISTED).find(|&i| pressed == entry_button(ui, i)) {
            self.chosen = self.entries[i];
        }
    }

    fn tick(&mut self, ui: &mut Ui) {
        ui.repaint(self);
    }
}

fn main(count: usize) -> usize {
    let Some([display, log, fs]) = grants(count) else {
        return 2;
    };
    let Some(mut screen) = Ui::open(display) else {
        return 3;
    };
    let mut app = App {
        display,
        log,
        fs,
        page: Page::Programs,
        entries: [None; LISTED],
        chosen: None,
        result: Text::of(format_args!("")),
        sure: None,
    };
    ui::run(&mut screen, &mut app, false);
    0
}

entry!(main);

#[cfg(not(target_os = "none"))]
fn main() {}
