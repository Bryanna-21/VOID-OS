//! The dialler. It is given the screen with the right to use the modem, and the contacts
//! to read. There is no sound yet, so a call connects but carries no voice.
#![cfg_attr(target_os = "none", no_std, no_main)]
use libos::contacts::Book;
use libos::edit::{DELETE, Field};
use libos::gfx::Rect;
use libos::modem::{Failed, Modem, NUMBER_MAX, quoted};
use libos::ui::{self, Screen, TOP, Ui};
use libos::*;

const KEYS: &[u8; 15] = b"123456789*0#+  ";
const ROWS: usize = 8;

#[derive(Clone, Copy, PartialEq)]
enum Call {
    None,
    Ringing,
    Calling,
    Connected,
}

struct App {
    modem: Modem,
    book: Book,
    number: Field,
    call: Call,
    /// Choosing from the contacts.
    picking: bool,
    page: usize,
    notice: &'static str,
}

/// Key `i` of the pad: 13 is DEL and 14 opens the contacts.
fn key(ui: &Ui, i: usize) -> Rect {
    let w = (ui.width - 40) / 3;
    Rect {
        x: 20 + (i % 3) * w + 3,
        y: TOP + 140 + (i / 3) * 70,
        w: w - 6,
        h: 62,
    }
}
fn action(ui: &Ui, i: usize) -> Rect {
    let w = (ui.width - 50) / 2;
    Rect {
        x: 20 + i * (w + 10),
        y: TOP + 140 + 5 * 70 + 10,
        w,
        h: 64,
    }
}
fn row(ui: &Ui, i: usize) -> Rect {
    Rect {
        x: 20,
        y: TOP + 20 + i * 56,
        w: ui.width - 40,
        h: 48,
    }
}

/// What an unasked-for line from the modem means. Returns true if the screen changed.
fn heard(line: &[u8], call: &mut Call, number: &mut Field) -> bool {
    match line {
        b"RING" if *call == Call::None => {
            *call = Call::Ringing;
            number.set(b"");
            println!("phone: ringing");
        }
        b"NO CARRIER" | b"BUSY" | b"NO ANSWER" if *call != Call::None => {
            *call = Call::None;
            println!("phone: call ended");
        }
        _ if line.starts_with(b"+CLIP: ") && *call == Call::Ringing => match quoted(line, 0) {
            Some(from) if libos::modem::valid_number(from) => number.set(from),
            _ => return false,
        },
        _ => return false,
    }
    true
}

impl App {
    fn listen(&mut self) -> bool {
        let (call, number) = (&mut self.call, &mut self.number);
        let mut changed = false;
        self.modem.poll(|l| changed |= heard(l, call, number));
        changed
    }

    /// Run a command, keeping what else the modem says meanwhile.
    fn ask(&mut self, command: &[u8]) -> Result<(), Failed> {
        let (call, number) = (&mut self.call, &mut self.number);
        self.modem.command(command, |l| {
            heard(l, call, number);
        })
    }

    fn start_call(&mut self) {
        self.notice = "";
        match self.modem.dial(self.number.text()) {
            Ok(()) => {
                self.call = Call::Calling;
                println!("phone: calling");
            }
            Err(e) => {
                self.notice = e.describe();
                println!("phone: could not call: {}", e.describe());
            }
        }
    }

    fn hang_up(&mut self) {
        // ATH also refuses a call that is ringing.
        match self.ask(b"ATH") {
            Ok(()) => {
                self.call = Call::None;
                println!("phone: hung up");
            }
            Err(e) => self.notice = e.describe(),
        }
    }
}

impl Screen for App {
    fn title(&self) -> &'static [u8] {
        b"PHONE"
    }

    fn draw(&mut self, ui: &mut Ui) {
        if self.picking {
            for i in 0..ROWS {
                if let Some(c) = self.book.get(self.page * ROWS + i) {
                    ui.button(row(ui, i), ui::PANEL, c.name(), 2);
                }
            }
            let label: &[u8] = if self.book.len() > ROWS { b"MORE" } else { b"" };
            if !label.is_empty() {
                ui.button(action(ui, 0), ui::PANEL, label, 2);
            }
            ui.button(action(ui, 1), ui::PANEL, b"BACK", 2);
            if self.book.is_empty() {
                ui.line(3, ui::GREY, b"NO CONTACTS YET");
            }
            return;
        }
        let state: &[u8] = match self.call {
            Call::None => self.notice.as_bytes(),
            Call::Ringing => b"INCOMING CALL",
            Call::Calling => b"CALLING",
            Call::Connected => b"IN CALL (NO SOUND YET)",
        };
        ui.line(0, ui::GREY, state);
        let name = self.book.name_of(self.number.text());
        if let Some(c) = &name {
            ui.line(1, ui::ACCENT, c.name());
        }
        ui.line(2, ui::WHITE, self.number.text());
        for (i, &k) in KEYS.iter().enumerate() {
            let one = [k];
            let label: &[u8] = match i {
                13 => b"DEL",
                14 => b"CONTACTS",
                _ => &one,
            };
            ui.button(key(ui, i), ui::PANEL, label, 2);
        }
        let (left, right): (&[u8], &[u8]) = match self.call {
            Call::Ringing => (b"ANSWER", b"DECLINE"),
            _ => (b"CALL", b"END"),
        };
        ui.button(action(ui, 0), 0x0016_a34a, left, 2);
        ui.button(action(ui, 1), 0x00b9_1c1c, right, 2);
    }

    fn button_at(&self, ui: &Ui, x: usize, y: usize) -> Option<Rect> {
        let actions = (0..2).map(|i| action(ui, i));
        if self.picking {
            let shown = self.book.len().saturating_sub(self.page * ROWS).min(ROWS);
            (0..shown)
                .map(|i| row(ui, i))
                .chain(actions)
                .find(|r| r.contains(x, y))
        } else {
            (0..KEYS.len())
                .map(|i| key(ui, i))
                .chain(actions)
                .find(|r| r.contains(x, y))
        }
    }

    fn press(&mut self, ui: &mut Ui, button: Rect) {
        if self.picking {
            if button == action(ui, 1) {
                self.picking = false;
            } else if button == action(ui, 0) && self.book.len() > ROWS {
                self.page = (self.page + 1) % self.book.len().div_ceil(ROWS);
            } else if let Some(c) = (0..ROWS)
                .find(|&i| row(ui, i) == button)
                .and_then(|i| self.book.get(self.page * ROWS + i))
            {
                self.number.set(c.number());
                self.picking = false;
            }
            return;
        }
        if button == action(ui, 0) {
            match self.call {
                Call::None => self.start_call(),
                Call::Ringing => match self.ask(b"ATA") {
                    Ok(()) => {
                        self.call = Call::Connected;
                        println!("phone: answered");
                    }
                    Err(e) => self.notice = e.describe(),
                },
                _ => {}
            }
        } else if button == action(ui, 1) {
            if self.call != Call::None {
                self.hang_up();
            }
        } else if let Some(i) = (0..KEYS.len()).find(|&i| key(ui, i) == button)
            && self.call == Call::None
        {
            self.notice = "";
            match i {
                13 => self.number.press(DELETE),
                14 => self.picking = true,
                _ => self.number.press(KEYS[i]),
            }
        }
    }

    fn drag(&mut self, _ui: &mut Ui, _phase: libos::touch::Phase, _x: usize, _y: usize) {}

    fn tick(&mut self, ui: &mut Ui) {
        if self.listen() {
            self.picking = false;
            ui.repaint(self);
        }
    }

    fn close(&mut self) {
        // No call is left running with nothing on the screen to end it.
        if self.call != Call::None {
            self.hang_up();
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
        number: Field::new(NUMBER_MAX),
        call: Call::None,
        picking: false,
        page: 0,
        notice: "",
    };
    close(contacts);
    let ready = if app.modem.present() {
        app.modem.start()
    } else {
        Err(Failed::Absent)
    };
    if let Err(e) = ready {
        app.notice = e.describe();
    }
    println!(
        "phone: {}",
        ready.map_or_else(Failed::describe, |()| "ready")
    );
    ui::run(&mut screen, &mut app, false);
    0
}

entry!(main);

#[cfg(not(target_os = "none"))]
fn main() {}
