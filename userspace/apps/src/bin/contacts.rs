//! The address book, kept in one file that PHONE and MESSAGES may read. It is given that
//! file and can reach nothing else.
#![cfg_attr(target_os = "none", no_std, no_main)]
use libos::contacts::{Book, Contact, NAME_LEN};
use libos::edit::{Field, Shift};
use libos::gfx::Rect;
use libos::modem::NUMBER_MAX;
use libos::ui::{self, Screen, TOP, Ui};
use libos::*;

/// Rows of names shown at once.
const ROWS: usize = 8;

#[derive(Clone, Copy, PartialEq)]
enum View {
    List,
    One(usize),
    New,
}

struct App {
    file: usize,
    book: Book,
    view: View,
    page: usize,
    name: Field,
    number: Field,
    /// Typing the number rather than the name.
    on_number: bool,
    shift: Shift,
    notice: &'static str,
}

fn row(ui: &Ui, i: usize) -> Rect {
    Rect {
        x: 20,
        y: TOP + 80 + i * 56,
        w: ui.width - 40,
        h: 48,
    }
}
/// Buttons side by side, above the list.
fn top(ui: &Ui, i: usize) -> Rect {
    let w = (ui.width - 50) / 2;
    Rect {
        x: 20 + i * (w + 10),
        y: TOP + 12,
        w,
        h: 48,
    }
}
fn box_of(ui: &Ui, i: usize) -> Rect {
    Rect {
        x: 20,
        y: TOP + 76 + i * 72,
        w: ui.width - 40,
        h: 60,
    }
}

impl App {
    fn keyboard_button(&self, ui: &Ui, x: usize, y: usize) -> Option<Rect> {
        ui::key_at(ui::keyboard_area(ui), x, y, self.shift)
    }
}

impl Screen for App {
    fn title(&self) -> &'static [u8] {
        b"CONTACTS"
    }

    fn draw(&mut self, ui: &mut Ui) {
        match self.view {
            View::List => {
                ui.button(top(ui, 0), ui::ACCENT, b"NEW", 2);
                if self.book.len() > ROWS {
                    ui.button(top(ui, 1), ui::PANEL, b"MORE", 2);
                }
                for i in 0..ROWS {
                    if let Some(c) = self.book.get(self.page * ROWS + i) {
                        ui.button(row(ui, i), ui::PANEL, c.name(), 2);
                    }
                }
                if self.book.is_empty() {
                    ui.line(3, ui::GREY, b"NO CONTACTS YET");
                }
            }
            View::One(i) => {
                ui.button(top(ui, 0), ui::PANEL, b"BACK", 2);
                ui.button(top(ui, 1), ui::PANEL, b"DELETE", 2);
                if let Some(c) = self.book.get(i) {
                    ui.line(3, ui::WHITE, c.name());
                    ui.line(5, ui::GREY, c.number());
                }
            }
            View::New => {
                ui.button(top(ui, 0), ui::PANEL, b"BACK", 2);
                ui.button(top(ui, 1), ui::ACCENT, b"SAVE", 2);
                ui::field(
                    ui,
                    box_of(ui, 0),
                    b"NAME",
                    self.name.text(),
                    !self.on_number,
                );
                ui::field(
                    ui,
                    box_of(ui, 1),
                    b"NUMBER",
                    self.number.text(),
                    self.on_number,
                );
                ui::keyboard(ui, ui::keyboard_area(ui), self.shift);
            }
        }
        let y = box_of(ui, 2).y + 4;
        if self.view == View::New {
            ui.canvas.text(20, y, 2, ui::GREY, self.notice.as_bytes());
        }
    }

    fn button_at(&self, ui: &Ui, x: usize, y: usize) -> Option<Rect> {
        let mut found = match self.view {
            View::List => (0..ROWS)
                .map(|i| row(ui, i))
                .take(self.book.len().saturating_sub(self.page * ROWS))
                .find(|r| r.contains(x, y)),
            View::One(_) => None,
            View::New => (0..2)
                .map(|i| box_of(ui, i))
                .find(|r| r.contains(x, y))
                .or_else(|| self.keyboard_button(ui, x, y)),
        };
        if found.is_none() {
            found = (0..2).map(|i| top(ui, i)).find(|r| r.contains(x, y));
        }
        found
    }

    fn press(&mut self, ui: &mut Ui, button: Rect) {
        match self.view {
            View::List => {
                if button == top(ui, 0) {
                    self.view = View::New;
                    self.name.set(b"");
                    self.number.set(b"");
                    self.on_number = false;
                    self.shift = Shift::Off;
                    self.notice = "";
                } else if button == top(ui, 1) && self.book.len() > ROWS {
                    self.page = (self.page + 1) % self.book.len().div_ceil(ROWS);
                } else if let Some(i) = (0..ROWS).find(|&i| row(ui, i) == button) {
                    let i = self.page * ROWS + i;
                    if self.book.get(i).is_some() {
                        self.view = View::One(i);
                    }
                }
            }
            View::One(i) => {
                if button == top(ui, 1) {
                    let mut next = self.book;
                    next.remove(i);
                    if next.save(self.file) {
                        self.book = next;
                        self.page = 0;
                        println!("contacts: deleted, {} left", self.book.len());
                    }
                }
                self.view = View::List;
            }
            View::New => {
                if button == top(ui, 0) {
                    self.view = View::List;
                } else if button == top(ui, 1) {
                    let Some(c) = Contact::new(self.name.text(), self.number.text()) else {
                        self.notice = "NEEDS A NAME AND NUMBER";
                        return;
                    };
                    let mut next = self.book;
                    if next.add(c) && next.save(self.file) {
                        self.book = next;
                        self.view = View::List;
                        println!("contacts: saved, {} now", self.book.len());
                    } else {
                        self.notice = "COULD NOT SAVE";
                    }
                } else if button == box_of(ui, 0) {
                    self.on_number = false;
                } else if button == box_of(ui, 1) {
                    self.on_number = true;
                } else if let Some(k) = ui::key_of(ui::keyboard_area(ui), button, self.shift)
                    && let Some(c) = self.shift.tap(k)
                {
                    if self.on_number {
                        self.number.press(c);
                    } else {
                        self.name.press(c);
                    }
                    self.notice = "";
                }
            }
        }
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
        book: Book::load(file),
        view: View::List,
        page: 0,
        name: Field::new(NAME_LEN),
        number: Field::new(NUMBER_MAX),
        on_number: false,
        shift: Shift::Off,
        notice: "",
    };
    println!("contacts: {} loaded", app.book.len());
    ui::run(&mut screen, &mut app, false);
    0
}

entry!(main);

#[cfg(not(target_os = "none"))]
fn main() {}
