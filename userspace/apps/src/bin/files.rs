//! The file manager: list files, then rename or move, copy and delete them. It is given
//! the files with read and write access; the kernel still protects the system's programs.
#![cfg_attr(target_os = "none", no_std, no_main)]
use libos::edit::{self, KEYS, Shift};
use libos::gfx::{CELL, Rect};
use libos::io;
use libos::touch::Phase;
use libos::ui::{self, Screen, TOP, Text, Ui};
use libos::*;

/// A file's name, or one being typed.
#[derive(Clone, Copy)]
struct Name {
    bytes: [u8; NAME_MAX],
    len: usize,
}

impl Name {
    const NONE: Name = Name {
        bytes: [0; NAME_MAX],
        len: 0,
    };

    fn of(text: &[u8]) -> Name {
        let mut n = Name::NONE;
        for &b in text {
            n.push(b);
        }
        n
    }

    fn push(&mut self, b: u8) {
        if self.len < NAME_MAX {
            self.bytes[self.len] = b;
            self.len += 1;
        }
    }

    fn text(&self) -> &str {
        core::str::from_utf8(&self.bytes[..self.len]).unwrap_or("")
    }

    fn is_system(&self) -> bool {
        self.bytes[..self.len].starts_with(SYSTEM_DIR)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum View {
    List,
    /// One file; `armed` after DELETE was pressed once.
    File {
        armed: bool,
    },
    Rename,
}

struct Files {
    fs: usize,
    view: View,
    /// The file being looked at.
    name: Name,
    /// The new name, while renaming.
    typed: Name,
    shift: Shift,
    message: &'static str,
    /// Index of the file on the first row.
    first: usize,
    /// Where a drag began, and the first row then.
    drag: Option<(usize, usize)>,
}

/// Height of a row, as `Ui::line` draws them.
const ROW: usize = 30;
const RENAME: usize = 0;
const COPY: usize = 1;
const DELETE: usize = 2;
const BACK: usize = 3;

fn rows(ui: &Ui) -> usize {
    (ui.body().h - 70) / ROW
}

fn action(ui: &Ui, i: usize) -> Rect {
    Rect {
        x: 20,
        y: TOP + 130 + i * 70,
        w: ui.width - 40,
        h: 56,
    }
}

fn keyboard(ui: &Ui) -> Rect {
    let body = ui.body();
    let h = body.h * 9 / 20;
    Rect {
        y: body.y + body.h - h,
        h,
        ..body
    }
}

fn cancel(ui: &Ui) -> Rect {
    Rect {
        y: keyboard(ui).y - 70,
        ..action(ui, 0)
    }
}

impl Files {
    fn count(&self) -> usize {
        let mut name = [0u8; NAME_MAX];
        let mut n = 0;
        while list(self.fs, n, &mut name) >= 0 {
            n += 1;
        }
        n
    }

    fn exists(&self, name: &str) -> bool {
        let h = open(self.fs, name, 0);
        if h >= 0 {
            close(h as usize);
        }
        h >= 0
    }

    /// "NAME.copy", or "NAME.copy2" and so on if that is taken.
    fn copy(&mut self) {
        for i in 1..10 {
            let mut to = self.name;
            let tail: &[u8] = b".copy";
            tail.iter().for_each(|&b| to.push(b));
            if i > 1 {
                to.push(b'0' + i);
            }
            if to.len != self.name.len + tail.len() + usize::from(i > 1) {
                self.message = "THE NAME IS TOO LONG";
                return;
            }
            if !self.exists(to.text()) {
                match io::copy_file(self.fs, self.name.text(), to.text()) {
                    Ok(()) => {
                        println!("files: copied {} to {}", self.name.text(), to.text());
                        self.view = View::List;
                    }
                    Err(_) => self.message = "COULD NOT COPY",
                }
                return;
            }
        }
        self.message = "TOO MANY COPIES";
    }

    fn delete(&mut self) {
        if remove(self.fs, self.name.text()) == 0 {
            println!("files: deleted {}", self.name.text());
            self.view = View::List;
        } else {
            self.message = "COULD NOT DELETE";
        }
    }

    fn finish_rename(&mut self) {
        if self.typed.text() == self.name.text() {
            self.view = View::File { armed: false };
        } else if self.exists(self.typed.text()) {
            self.message = "THAT NAME IS TAKEN";
        } else if io::move_file(self.fs, self.name.text(), self.typed.text()).is_ok() {
            println!(
                "files: renamed {} to {}",
                self.name.text(),
                self.typed.text()
            );
            self.view = View::List;
        } else {
            self.message = "COULD NOT RENAME";
        }
    }

    fn open_row(&mut self, ui: &Ui, y: usize) {
        let Some(row) = y.checked_sub(TOP + 16).map(|d| d / ROW) else {
            return;
        };
        let mut name = [0u8; NAME_MAX];
        let n = list(self.fs, self.first + row, &mut name);
        if row < rows(ui) && n > 0 {
            self.name = Name::of(&name[..n as usize]);
            self.view = View::File { armed: false };
            self.message = "";
            println!("files: opened {}", self.name.text());
        }
    }

    fn draw_list(&mut self, ui: &mut Ui) {
        let total = self.count();
        let rows = rows(ui);
        self.first = self.first.min(total.saturating_sub(rows));
        let mut name = [0u8; NAME_MAX];
        for i in 0..rows {
            let n = list(self.fs, self.first + i, &mut name);
            if n < 0 {
                break;
            }
            ui.line(i, ui::WHITE, &name[..n as usize]);
        }
        if total > rows {
            let shown = Text::of(format_args!(
                "{}-{} OF {total}  DRAG TO SCROLL",
                self.first + 1,
                self.first + rows
            ));
            ui.line(rows, ui::GREY, shown.get());
        }
    }

    /// A name that may be wider than the screen, on as many lines as it needs.
    fn wrapped(ui: &mut Ui, y: usize, text: &[u8]) {
        let fits = ((ui.width - 40) / (CELL * 2)).max(1);
        for (i, part) in text.chunks(fits).enumerate() {
            ui.canvas.text(20, y + i * 24, 2, ui::WHITE, part);
        }
    }
}

impl Screen for Files {
    fn title(&self) -> &'static [u8] {
        b"FILES"
    }

    fn draw(&mut self, ui: &mut Ui) {
        match self.view {
            View::List => self.draw_list(ui),
            View::File { armed } => {
                Self::wrapped(ui, TOP + 24, self.name.text().as_bytes());
                if self.name.is_system() {
                    ui.canvas
                        .text(20, TOP + 100, 2, ui::GREY, b"PART OF THE SYSTEM");
                } else {
                    ui.button(action(ui, RENAME), ui::PANEL, b"RENAME OR MOVE", 2);
                    ui.button(action(ui, COPY), ui::PANEL, b"COPY", 2);
                    let (fill, label): (u32, &[u8]) = if armed {
                        (ui::ACCENT, b"TAP AGAIN TO DELETE")
                    } else {
                        (ui::PANEL, b"DELETE")
                    };
                    ui.button(action(ui, DELETE), fill, label, 2);
                }
                ui.button(action(ui, BACK), ui::PANEL, b"BACK", 2);
                ui.canvas.text(
                    20,
                    action(ui, BACK).y + 80,
                    2,
                    ui::WHITE,
                    self.message.as_bytes(),
                );
            }
            View::Rename => {
                ui.canvas.text(20, TOP + 24, 2, ui::GREY, b"NEW NAME");
                Self::wrapped(ui, TOP + 56, self.typed.text().as_bytes());
                ui.canvas
                    .text(20, TOP + 140, 2, ui::WHITE, self.message.as_bytes());
                ui.button(cancel(ui), ui::PANEL, b"CANCEL", 2);
                let keys = keyboard(ui);
                for i in 0..KEYS {
                    let (k, r) = edit::key(keys, i, self.shift);
                    let one = [k];
                    let label: &[u8] = match k {
                        edit::SHIFT if self.shift == Shift::Locked => b"CAPS",
                        edit::SHIFT => b"SHIFT",
                        edit::SPACE => b"SPACE",
                        edit::ENTER => b"ENTER",
                        edit::DELETE => b"DEL",
                        _ => &one,
                    };
                    let lit = k == edit::SHIFT && self.shift != Shift::Off;
                    ui.button(r, if lit { ui::ACCENT } else { ui::PANEL }, label, 2);
                }
            }
        }
    }

    fn button_at(&self, ui: &Ui, x: usize, y: usize) -> Option<Rect> {
        match self.view {
            View::List => None,
            View::File { .. } => {
                let first = if self.name.is_system() { BACK } else { RENAME };
                (first..=BACK)
                    .map(|i| action(ui, i))
                    .find(|r| r.contains(x, y))
            }
            View::Rename => (0..KEYS)
                .map(|i| edit::key(keyboard(ui), i, self.shift).1)
                .chain([cancel(ui)])
                .find(|r| r.contains(x, y)),
        }
    }

    fn press(&mut self, ui: &mut Ui, pressed: Rect) {
        self.message = "";
        match self.view {
            View::List => {}
            View::File { armed } => {
                let which = (RENAME..=BACK).find(|&i| action(ui, i) == pressed);
                self.view = View::File { armed: false };
                match which {
                    Some(RENAME) => {
                        self.typed = self.name;
                        self.shift = Shift::Off;
                        self.view = View::Rename;
                    }
                    Some(COPY) => self.copy(),
                    Some(DELETE) if armed => self.delete(),
                    Some(DELETE) => self.view = View::File { armed: true },
                    _ => self.view = View::List,
                }
            }
            View::Rename => {
                if pressed == cancel(ui) {
                    self.view = View::File { armed: false };
                    return;
                }
                let keys = keyboard(ui);
                let key = (0..KEYS)
                    .map(|i| edit::key(keys, i, self.shift))
                    .find(|k| k.1 == pressed);
                match key.and_then(|k| self.shift.tap(k.0)) {
                    Some(edit::ENTER) => self.finish_rename(),
                    Some(edit::DELETE) => self.typed.len = self.typed.len.saturating_sub(1),
                    Some(c) => self.typed.push(c),
                    None => {}
                }
            }
        }
    }

    fn drag(&mut self, ui: &mut Ui, phase: Phase, _x: usize, y: usize) {
        if self.view != View::List {
            return;
        }
        if phase == Phase::Down {
            self.drag = Some((y, self.first));
            return;
        }
        let Some((from, first)) = self.drag else {
            return;
        };
        let next = edit::scrolled(first, from, y, ROW, self.count(), rows(ui));
        if next != self.first {
            self.first = next;
            ui.repaint(self);
        }
        if phase == Phase::Up {
            self.drag = None;
            // A finger that hardly moved was a tap on a row.
            if self.first == first && y.abs_diff(from) < ROW / 2 {
                self.open_row(ui, y);
                ui.repaint(self);
            } else {
                println!("files: showing from {}", self.first + 1);
            }
        }
    }
}

fn main(count: usize) -> usize {
    let Some([display, fs]) = grants(count) else {
        return 2;
    };
    // It may change files, but it may not hand that power to anyone else.
    if spawn(fs, "sys/probe", fs, RIGHT_GRANT, 0) != E_PERM {
        println!("files: FAIL could pass the files on");
        return 4;
    }
    let Some(mut screen) = Ui::open(display) else {
        return 3;
    };
    let mut files = Files {
        fs,
        view: View::List,
        name: Name::NONE,
        typed: Name::NONE,
        shift: Shift::Off,
        message: "",
        first: 0,
        drag: None,
    };
    ui::run(&mut screen, &mut files, false);
    0
}

entry!(main);

#[cfg(not(target_os = "none"))]
fn main() {}
