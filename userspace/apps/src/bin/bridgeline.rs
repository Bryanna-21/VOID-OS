//! BridgeLine, the web browser: plain `http://` pages and local files, shown as text with
//! links. It is given the screen with the right to use the network, the files to read, and
//! one file for its bookmarks. It runs no scripts.
#![cfg_attr(target_os = "none", no_std, no_main)]
use libos::edit::{self, Shift, scrolled};
use libos::gfx::{CELL, Rect};
use libos::html::{Layout, Line, Link};
use libos::http::{self, Address};
use libos::touch::Phase;
use libos::ui::{self, Screen, TOP, Text, Ui};
use libos::*;

/// The largest page read, with its headers.
const PAGE_BYTES: usize = 128 * 1024;
const TEXT_BYTES: usize = 48 * 1024;
const LINES: usize = 1500;
const LINKS: usize = 300;
const HISTORY: usize = 8;
const BOOKMARKS: usize = 8;
/// Height of a line of the page, and where the page starts.
const LINE: usize = 26;
const BODY: usize = TOP + 92;

struct Browser {
    screen: usize,
    files: usize,
    bookmarks: usize,
    raw: &'static mut [u8],
    layout: Layout<'static>,
    /// The page shown; empty on the start page.
    url: Address,
    history: [Address; HISTORY],
    depth: usize,
    /// The address being typed, while the keyboard is up.
    typing: Option<Address>,
    shift: Shift,
    message: Text,
    first: usize,
    drag: Option<(usize, usize)>,
    saved: [Address; BOOKMARKS],
    saved_count: usize,
}

/// Memory for `count` values, never given back.
fn room<T: Clone>(count: usize, value: T) -> Option<&'static mut [T]> {
    let memory = map((count * core::mem::size_of::<T>()).div_ceil(4096)).ok()? as *mut T;
    // SAFETY: freshly mapped, page aligned, large enough and never unmapped; every value
    // is written before the slice is made.
    unsafe {
        for i in 0..count {
            memory.add(i).write(value.clone());
        }
        Some(core::slice::from_raw_parts_mut(memory, count))
    }
}

fn button(ui: &Ui, i: usize) -> Rect {
    // BACK, the address, SAVE.
    let side = 90;
    let (x, w) = match i {
        0 => (8, side),
        1 => (side + 16, ui.width - 2 * side - 32),
        _ => (ui.width - side - 8, side),
    };
    Rect {
        x,
        y: TOP + 8,
        w,
        h: 44,
    }
}

fn rows(ui: &Ui) -> usize {
    let body = ui.body();
    (body.y + body.h - BODY) / LINE
}

fn line_rect(ui: &Ui, row: usize) -> Rect {
    Rect {
        x: 12,
        y: BODY + row * LINE,
        w: ui.width - 24,
        h: LINE,
    }
}

impl Browser {
    fn load_bookmarks(&mut self) {
        let mut stored = [0u8; BOOKMARKS * (http::ADDRESS_MAX + 1)];
        seek(self.bookmarks, 0);
        let n = read(self.bookmarks, &mut stored).max(0) as usize;
        self.saved_count = 0;
        for line in stored[..n].split(|&b| b == b'\n') {
            let address = core::str::from_utf8(line).ok().and_then(Address::new);
            if let Some(a) = address.filter(|a| !a.as_str().is_empty())
                && self.saved_count < BOOKMARKS
            {
                self.saved[self.saved_count] = a;
                self.saved_count += 1;
            }
        }
    }

    /// Add the page to the bookmarks, or take it off if it is there.
    fn toggle_bookmark(&mut self) {
        if self.url.as_str().is_empty() {
            return;
        }
        let at = self.saved[..self.saved_count]
            .iter()
            .position(|a| *a == self.url);
        match at {
            Some(i) => {
                self.saved.copy_within(i + 1..self.saved_count, i);
                self.saved_count -= 1;
                self.message = Text::of(format_args!("BOOKMARK REMOVED"));
            }
            None if self.saved_count == BOOKMARKS => {
                self.message = Text::of(format_args!("BOOKMARKS ARE FULL"));
                println!("bridgeline: bookmarks are full");
                return;
            }
            None => {
                self.saved[self.saved_count] = self.url;
                self.saved_count += 1;
                self.message = Text::of(format_args!("BOOKMARKED"));
            }
        }
        // The file keeps its length, so what is left over is blanked with new lines.
        let mut stored = [b'\n'; BOOKMARKS * (http::ADDRESS_MAX + 1)];
        let mut len = 0;
        for a in &self.saved[..self.saved_count] {
            let s = a.as_str().as_bytes();
            stored[len..len + s.len()].copy_from_slice(s);
            len += s.len() + 1;
        }
        seek(self.bookmarks, 0);
        let written = fwrite(self.bookmarks, &stored);
        if written != stored.len() as isize {
            self.message = Text::of(format_args!("COULD NOT SAVE"));
            println!("bridgeline: could not save bookmarks, wrote {written}");
        } else {
            println!("bridgeline: {} bookmarks", self.saved_count);
        }
    }

    /// Read `address` into the buffer: its length, whether it is HTML, and where it was.
    fn fetch(&mut self, address: &str) -> Result<(usize, bool, Address), &'static str> {
        if let Some(name) = address.strip_prefix("file:") {
            let (raw, mut len, mut whole) = (&mut *self.raw, 0, true);
            io::read_file(self.files, name, |piece| {
                let n = piece.len().min(raw.len() - len);
                raw[len..len + n].copy_from_slice(&piece[..n]);
                len += n;
                whole &= n == piece.len();
            })
            .map_err(io::describe)?;
            if !whole {
                return Err("the file is too large");
            }
            let html = name.ends_with(".html") || name.ends_with(".htm");
            return Ok((len, html, Address::new(address).unwrap_or_default()));
        }
        let r = http::get(self.screen, address, self.raw).map_err(|e| e.describe())?;
        if r.status != 200 {
            println!("bridgeline: status {}", r.status);
        }
        Ok((r.len, r.html, r.url))
    }

    fn open(&mut self, ui: &mut Ui, address: Address, remember: bool) {
        self.typing = None;
        self.message = Text::of(format_args!("LOADING"));
        ui.repaint(self);
        println!("bridgeline: loading {}", address.as_str());
        let columns = (ui.width - 40) / (CELL * 2);
        match self.fetch(address.as_str()) {
            Ok((len, html, url)) => {
                if remember && !self.url.as_str().is_empty() {
                    if self.depth == HISTORY {
                        self.history.copy_within(1.., 0);
                        self.depth -= 1;
                    }
                    self.history[self.depth] = self.url;
                    self.depth += 1;
                }
                self.url = url;
                self.first = 0;
                self.layout.clear(columns);
                if html {
                    self.layout.html(&self.raw[..len]);
                } else {
                    self.layout.plain(&self.raw[..len]);
                }
                self.message = if self.layout.cut {
                    Text::of(format_args!("PAGE CUT SHORT"))
                } else {
                    Text::of(format_args!(""))
                };
                println!(
                    "bridgeline: shown {} lines {} links {}",
                    url.as_str(),
                    self.layout.line_count,
                    self.layout.link_count
                );
            }
            Err(why) => {
                // The buffer may hold half of something else now.
                self.layout.clear(columns);
                self.url = address;
                self.message = Text::of(format_args!("{why}"));
                println!("bridgeline: failed: {why}");
            }
        }
    }

    fn follow(&mut self, ui: &mut Ui, link: usize) {
        let at = self.layout.link(link);
        let start = at.start as usize;
        let href = self
            .raw
            .get(start..start + usize::from(at.len))
            .and_then(|b| core::str::from_utf8(b).ok());
        match href.and_then(|h| http::join(self.url.as_str(), h)) {
            // A page from the network may not lead into the files on this machine.
            Some(to)
                if to.as_str().starts_with("file:") && !self.url.as_str().starts_with("file:") =>
            {
                self.message = Text::of(format_args!("LINK NOT ALLOWED"));
            }
            Some(to) => self.open(ui, to, true),
            None => self.message = Text::of(format_args!("CANNOT FOLLOW THAT LINK")),
        }
    }

    fn back(&mut self, ui: &mut Ui) {
        if self.typing.take().is_some() {
            return;
        }
        if self.depth == 0 {
            self.url = Address::default();
            self.layout.clear((ui.width - 40) / (CELL * 2));
            self.message = Text::of(format_args!(""));
            return;
        }
        self.depth -= 1;
        self.open(ui, self.history[self.depth], false);
    }
}

/// What was typed, with `http://` put in front if it names no scheme.
fn complete(typed: Address) -> Address {
    let text = typed.as_str();
    if text.contains("://") || text.starts_with("file:") {
        return typed;
    }
    let mut full = Address::new("http://").unwrap_or_default();
    if full.push(text) { full } else { typed }
}

/// The end of an address, which is the part that tells pages apart.
fn tail(text: &[u8], room: usize) -> &[u8] {
    &text[text.len().saturating_sub(room)..]
}

impl Screen for Browser {
    fn title(&self) -> &'static [u8] {
        b"BRIDGELINE"
    }

    fn draw(&mut self, ui: &mut Ui) {
        ui.button(button(ui, 0), ui::PANEL, b"BACK", 2);
        let address = self.typing.unwrap_or(self.url);
        let field = button(ui, 1);
        let fits = (field.w - 8) / (CELL * 2);
        let shown: &[u8] = if address.as_str().is_empty() && self.typing.is_none() {
            b"TYPE ADDRESS"
        } else {
            tail(address.as_str().as_bytes(), fits)
        };
        let fill = if self.typing.is_some() {
            ui::ACCENT
        } else {
            ui::PANEL
        };
        ui.button(field, fill, shown, 2);
        ui.button(button(ui, 2), ui::PANEL, b"SAVE", 2);
        ui.canvas
            .text(12, TOP + 64, 2, ui::GREY, self.message.get());
        if self.typing.is_some() {
            ui::keyboard(ui, ui::keyboard_area(ui), self.shift);
            return;
        }
        if self.url.as_str().is_empty() {
            ui.canvas.text(12, BODY, 2, ui::GREY, b"BOOKMARKS");
            for i in 0..self.saved_count {
                let r = line_rect(ui, 2 + i * 2);
                let fits = (r.w - 8) / (CELL * 2);
                let name = self.saved[i];
                ui.button(r, ui::PANEL, tail(name.as_str().as_bytes(), fits), 2);
            }
            return;
        }
        for row in 0..rows(ui) {
            let i = self.first + row;
            if i >= self.layout.line_count {
                break;
            }
            let r = line_rect(ui, row);
            let (text, link) = self.layout.line(i);
            let colour = if link.is_some() {
                ui::ACCENT
            } else {
                ui::WHITE
            };
            ui.canvas.text(r.x + 4, r.y + 5, 2, colour, text);
        }
    }

    fn button_at(&self, ui: &Ui, x: usize, y: usize) -> Option<Rect> {
        if let Some(r) = (0..3).map(|i| button(ui, i)).find(|r| r.contains(x, y)) {
            return Some(r);
        }
        if self.typing.is_some() {
            return ui::key_at(ui::keyboard_area(ui), x, y, self.shift);
        }
        if self.url.as_str().is_empty() {
            return (0..self.saved_count)
                .map(|i| line_rect(ui, 2 + i * 2))
                .find(|r| r.contains(x, y));
        }
        (0..rows(ui))
            .filter(|&row| {
                let i = self.first + row;
                i < self.layout.line_count && self.layout.line(i).1.is_some()
            })
            .map(|row| line_rect(ui, row))
            .find(|r| r.contains(x, y))
    }

    fn press(&mut self, ui: &mut Ui, pressed: Rect) {
        if pressed == button(ui, 0) {
            self.back(ui);
        } else if pressed == button(ui, 1) {
            self.typing = match self.typing {
                Some(_) => None,
                None => Some(self.url),
            };
        } else if pressed == button(ui, 2) {
            self.toggle_bookmark();
        } else if let Some(mut typed) = self.typing {
            let area = ui::keyboard_area(ui);
            let Some(k) = ui::key_of(area, pressed, self.shift).and_then(|k| self.shift.tap(k))
            else {
                return;
            };
            match k {
                edit::ENTER if !typed.as_str().is_empty() => {
                    self.open(ui, complete(typed), true);
                    return;
                }
                edit::DELETE => typed.pop(),
                edit::ENTER | edit::SPACE => {}
                _ => {
                    let one = [k];
                    typed.push(core::str::from_utf8(&one).unwrap_or(""));
                }
            }
            self.typing = Some(typed);
        } else if self.url.as_str().is_empty() {
            if let Some(i) = (0..self.saved_count).find(|&i| line_rect(ui, 2 + i * 2) == pressed) {
                self.open(ui, self.saved[i], true);
            }
        } else if let Some(row) = (0..rows(ui)).find(|&row| line_rect(ui, row) == pressed)
            && let Some(link) = self.layout.line(self.first + row).1
        {
            self.follow(ui, link);
        }
    }

    fn drag(&mut self, ui: &mut Ui, phase: Phase, _x: usize, y: usize) {
        if self.typing.is_some() {
            return;
        }
        if phase == Phase::Down {
            self.drag = (y >= BODY).then_some((y, self.first));
            return;
        }
        if let Some((from, first)) = self.drag {
            let to = scrolled(first, from, y, LINE, self.layout.line_count, rows(ui));
            if to != self.first {
                self.first = to;
                ui.repaint(self);
            }
        }
    }
}

fn main(count: usize) -> usize {
    let Some([screen, files, bookmarks]) = grants(count) else {
        return 2;
    };
    let Some(mut ui) = Ui::open(screen) else {
        return 1;
    };
    let (Some(raw), Some(text), Some(lines), Some(links)) = (
        room(PAGE_BYTES, 0u8),
        room(TEXT_BYTES, 0u8),
        room(LINES, Line::default()),
        room(LINKS, Link::default()),
    ) else {
        println!("bridgeline: not enough memory");
        return 1;
    };
    let mut browser = Browser {
        screen,
        files,
        bookmarks,
        raw,
        layout: Layout::new(text, lines, links, (ui.width - 40) / (CELL * 2)),
        url: Address::default(),
        history: [Address::default(); HISTORY],
        depth: 0,
        typing: None,
        shift: Shift::Off,
        message: Text::of(format_args!("")),
        first: 0,
        drag: None,
        saved: [Address::default(); BOOKMARKS],
        saved_count: 0,
    };
    browser.load_bookmarks();
    println!("bridgeline: ready");
    ui::run(&mut ui, &mut browser, false);
    0
}

entry!(main);

#[cfg(not(target_os = "none"))]
fn main() {}
