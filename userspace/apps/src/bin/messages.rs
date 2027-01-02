//! Text messages, kept by the modem (on the SIM of a real phone). It is given the screen
//! with the right to use the modem, and the contacts to read.
#![cfg_attr(target_os = "none", no_std, no_main)]
use libos::contacts::Book;
use libos::edit::{Field, Shift};
use libos::gfx::{CELL, Rect};
use libos::modem::{Failed, Modem, NUMBER_MAX, SMS_MAX, index_of, quoted, valid_number};
use libos::ui::{self, Screen, TOP, Text, Ui};
use libos::*;

/// Messages kept on screen; the modem may hold more.
const MOST: usize = 30;
const ROWS: usize = 8;

#[derive(Clone, Copy)]
struct Sms {
    index: u32,
    from: Field,
    text: Field,
}

#[derive(Clone, Copy, PartialEq)]
enum View {
    List,
    One(usize),
    Write,
}

struct App {
    modem: Modem,
    book: Book,
    /// The newest last.
    all: [Option<Sms>; MOST],
    count: usize,
    view: View,
    page: usize,
    to: Field,
    text: Field,
    on_text: bool,
    shift: Shift,
    notice: &'static str,
}

fn top(ui: &Ui, i: usize) -> Rect {
    let w = (ui.width - 50) / 2;
    Rect {
        x: 20 + i * (w + 10),
        y: TOP + 12,
        w,
        h: 48,
    }
}
fn row(ui: &Ui, i: usize) -> Rect {
    Rect {
        x: 20,
        y: TOP + 80 + i * 56,
        w: ui.width - 40,
        h: 48,
    }
}
fn to_box(ui: &Ui) -> Rect {
    Rect {
        x: 20,
        y: TOP + 72,
        w: ui.width - 40,
        h: 52,
    }
}
fn text_box(ui: &Ui) -> Rect {
    let y = TOP + 134;
    Rect {
        x: 20,
        y,
        w: ui.width - 40,
        h: ui::keyboard_area(ui).y - y - 34,
    }
}

impl App {
    /// Fetch the list again. The newest `MOST` are kept.
    fn load(&mut self) {
        let mut all = [None::<Sms>; MOST];
        let mut count = 0;
        // Whether the next line continues the message last started.
        let mut open = false;
        let result = self.modem.command(b"AT+CMGL=\"ALL\"", |line| {
            if let Some(index) = index_of(line, b"+CMGL: ") {
                let mut sms = Sms {
                    index,
                    from: Field::new(NUMBER_MAX),
                    text: Field::new(SMS_MAX),
                };
                sms.from.set(quoted(line, 1).unwrap_or(b""));
                if count == MOST {
                    all.copy_within(1.., 0);
                    count -= 1;
                }
                all[count] = Some(sms);
                count += 1;
                open = true;
            } else if open && let Some(sms) = &mut all[count - 1] {
                for &b in line {
                    // Anything unprintable shows as a question mark.
                    sms.text
                        .press(if (0x20..0x7f).contains(&b) { b } else { b'?' });
                }
                open = false;
            }
        });
        match result {
            Ok(()) => {
                self.all = all;
                self.count = count;
                self.page = 0;
                println!("messages: {count} listed");
            }
            Err(e) => self.notice = e.describe(),
        }
    }

    /// The message in row `i` of the current page, newest first.
    fn shown(&self, i: usize) -> Option<usize> {
        self.count.checked_sub(1 + self.page * ROWS + i)
    }

    fn who(&self, number: &[u8]) -> Text {
        let contact = self.book.name_of(number);
        let shown = contact.as_ref().map_or(number, |c| c.name());
        Text::of(format_args!(
            "{}",
            core::str::from_utf8(shown).unwrap_or("?")
        ))
    }

    fn write_to(&mut self, number: &[u8]) {
        self.view = View::Write;
        self.to.set(number);
        self.text.set(b"");
        self.on_text = !number.is_empty();
        self.shift = Shift::Off;
        self.notice = "";
    }
}

impl Screen for App {
    fn title(&self) -> &'static [u8] {
        b"MESSAGES"
    }

    fn draw(&mut self, ui: &mut Ui) {
        match self.view {
            View::List => {
                ui.button(top(ui, 0), ui::ACCENT, b"NEW", 2);
                if self.count > ROWS {
                    ui.button(top(ui, 1), ui::PANEL, b"OLDER", 2);
                }
                for i in 0..ROWS {
                    let Some(sms) = self.shown(i).and_then(|n| self.all[n]) else {
                        break;
                    };
                    let who = self.who(sms.from.text());
                    ui.button(row(ui, i), ui::PANEL, who.get(), 2);
                }
                if self.count == 0 {
                    let text: &[u8] = if self.notice.is_empty() {
                        b"NO MESSAGES"
                    } else {
                        self.notice.as_bytes()
                    };
                    ui.line(3, ui::GREY, text);
                }
            }
            View::One(i) => {
                ui.button(top(ui, 0), ui::PANEL, b"BACK", 2);
                ui.button(top(ui, 1), ui::ACCENT, b"REPLY", 2);
                let Some(sms) = self.all[i] else {
                    return;
                };
                ui.line(2, ui::ACCENT, self.who(sms.from.text()).get());
                ui.line(3, ui::GREY, sms.from.text());
                let columns = (ui.width - 40) / (CELL * 2);
                for (n, line) in sms.text.text().chunks(columns).enumerate() {
                    ui.line(5 + n, ui::WHITE, line);
                }
                ui.button(row(ui, ROWS), ui::PANEL, b"DELETE", 2);
            }
            View::Write => {
                ui.button(top(ui, 0), ui::PANEL, b"BACK", 2);
                ui.button(top(ui, 1), ui::ACCENT, b"SEND", 2);
                ui::field(ui, to_box(ui), b"TO", self.to.text(), !self.on_text);
                ui::field(ui, text_box(ui), b"MESSAGE", self.text.text(), self.on_text);
                let keys = ui::keyboard_area(ui);
                let status = Text::of(format_args!(
                    "{}/{SMS_MAX} {}",
                    self.text.text().len(),
                    self.notice
                ));
                ui.canvas.text(20, keys.y - 24, 2, ui::GREY, status.get());
                ui::keyboard(ui, keys, self.shift);
            }
        }
    }

    fn button_at(&self, ui: &Ui, x: usize, y: usize) -> Option<Rect> {
        let mut found = match self.view {
            View::List => (0..ROWS)
                .filter(|&i| self.shown(i).is_some())
                .map(|i| row(ui, i))
                .find(|r| r.contains(x, y)),
            View::One(_) => Some(row(ui, ROWS)).filter(|r| r.contains(x, y)),
            View::Write => [to_box(ui), text_box(ui)]
                .into_iter()
                .find(|r| r.contains(x, y))
                .or_else(|| ui::key_at(ui::keyboard_area(ui), x, y, self.shift)),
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
                    self.write_to(b"");
                } else if button == top(ui, 1) && self.count > ROWS {
                    self.page = (self.page + 1) % self.count.div_ceil(ROWS);
                } else if let Some(n) = (0..ROWS)
                    .find(|&i| row(ui, i) == button)
                    .and_then(|i| self.shown(i))
                {
                    self.view = View::One(n);
                }
            }
            View::One(i) => {
                let Some(sms) = self.all[i] else {
                    self.view = View::List;
                    return;
                };
                if button == top(ui, 1) && valid_number(sms.from.text()) {
                    self.write_to(sms.from.text());
                    return;
                }
                if button == row(ui, ROWS) {
                    match self.modem.delete_sms(sms.index) {
                        Ok(()) => {
                            println!("messages: deleted");
                            self.load();
                        }
                        Err(e) => self.notice = e.describe(),
                    }
                }
                self.view = View::List;
            }
            View::Write => {
                if button == top(ui, 0) {
                    self.view = View::List;
                    self.notice = "";
                } else if button == top(ui, 1) {
                    match self.modem.send_sms(self.to.text(), self.text.text()) {
                        Ok(()) => {
                            println!("messages: sent");
                            self.text.set(b"");
                            self.notice = "SENT";
                        }
                        Err(e) => {
                            println!("messages: not sent: {}", e.describe());
                            self.notice = match e {
                                Failed::Invalid => "NOT VALID",
                                _ => "NOT SENT",
                            };
                        }
                    }
                } else if button == to_box(ui) {
                    self.on_text = false;
                } else if button == text_box(ui) {
                    self.on_text = true;
                } else if let Some(k) = ui::key_of(ui::keyboard_area(ui), button, self.shift)
                    && let Some(c) = self.shift.tap(k)
                {
                    if self.on_text {
                        self.text.press(c);
                    } else {
                        self.to.press(c);
                    }
                    self.notice = "";
                }
            }
        }
    }

    fn tick(&mut self, ui: &mut Ui) {
        let mut arrived = false;
        self.modem.poll(|l| arrived |= l.starts_with(b"+CMTI:"));
        // The list moves when reloaded, so only while it is the thing on screen.
        if arrived && self.view == View::List {
            println!("messages: a new one arrived");
            self.load();
            ui.repaint(self);
        }
    }
}

fn main(count: usize) -> usize {
    let Some([display, contacts]) = grants(count) else {
        return 2;
    };
    let Some(mut screen) = Ui::open(display) else {
        return 3;
    };
    let mut app = App {
        modem: Modem::new(display),
        book: Book::load(contacts),
        all: [None; MOST],
        count: 0,
        view: View::List,
        page: 0,
        to: Field::new(NUMBER_MAX),
        text: Field::new(SMS_MAX),
        on_text: false,
        shift: Shift::Off,
        notice: "",
    };
    close(contacts);
    let ready = if app.modem.present() {
        app.modem.start()
    } else {
        Err(Failed::Absent)
    };
    match ready {
        Ok(()) => app.load(),
        Err(e) => {
            app.notice = e.describe();
            println!("messages: {}", e.describe());
        }
    }
    ui::run(&mut screen, &mut app, false);
    0
}

entry!(main);

#[cfg(not(target_os = "none"))]
fn main() {}
