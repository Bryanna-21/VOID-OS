//! EXILE Store: lists the apps in a catalog, from this machine or a web server, shows what
//! one may access, and installs it. It is given the screen with the rights to manage the
//! system and to use the network, and the files.
//!
//! A catalog is a text file with one app to a line: `name|LABEL|version|summary|location`.
//! In `location`, `{arch}` stands for the processor, and it is read relative to the catalog.
#![cfg_attr(target_os = "none", no_std, no_main)]
use libos::edit::{self, Shift};
use libos::gfx::{CELL, Rect};
use libos::http::{self, Address};
use libos::package::{self, HEADER, Manifest};
use libos::packages;
use libos::ui::{self, Screen, TOP, Text, Ui};
use libos::*;

/// Where the user's choice of catalog is kept.
const CHOICE: &str = "home/store.url";
const BUILT_IN: &str = "sys/store/catalog.txt";
const DOWNLOAD: &str = "home/download.vpk";
/// The largest package, with the headers of a web reply.
const BUFFER: usize = HEADER + package::MAX_PROGRAM + 8192;
const CATALOG: usize = 4096;
const LISTED: usize = 6;

#[derive(Clone, Copy)]
struct Item {
    name: [u8; 16],
    name_len: usize,
    version: u32,
    /// `LABEL` and summary, for the screen.
    label: Text,
    summary: Text,
    location: Address,
}

impl Item {
    fn name(&self) -> &str {
        core::str::from_utf8(&self.name[..self.name_len]).unwrap_or("")
    }

    fn parse(line: &str) -> Option<Item> {
        let mut fields = line.splitn(5, '|');
        let name = fields.next()?;
        let label = fields.next()?;
        let version = fields.next()?.parse().ok()?;
        let summary = fields.next()?;
        let location = fields.next()?.trim();
        if !package::valid_name(name) || label.is_empty() {
            return None;
        }
        let mut kept = [0; 16];
        kept[..name.len()].copy_from_slice(name.as_bytes());
        let arch = if cfg!(target_arch = "aarch64") {
            "aarch64"
        } else {
            "armv7"
        };
        let mut pieces = location.split("{arch}");
        let mut address = Address::new(pieces.next()?)?;
        for piece in pieces {
            if !(address.push(arch) && address.push(piece)) {
                return None;
            }
        }
        Some(Item {
            name: kept,
            name_len: name.len(),
            version,
            label: Text::of(format_args!("{label}")),
            summary: Text::of(format_args!("{summary}")),
            location: address,
        })
    }
}

/// A downloaded package waiting for a yes.
#[derive(Clone, Copy)]
struct Offer {
    item: Item,
    manifest: Manifest,
    len: usize,
}

struct Store {
    screen: usize,
    files: usize,
    buffer: &'static mut [u8],
    source: Address,
    items: [Option<Item>; LISTED],
    offer: Option<Offer>,
    typing: Option<Address>,
    shift: Shift,
    message: Text,
}

fn is_web(address: &str) -> bool {
    address.starts_with("http://")
}

/// Row `i` of the list.
fn row(ui: &Ui, i: usize) -> Rect {
    Rect {
        x: 20,
        y: TOP + 100 + i * 80,
        w: ui.width - 40,
        h: 70,
    }
}

/// SOURCE, then REFRESH; or INSTALL, then CANCEL.
fn answer(ui: &Ui, i: usize) -> Rect {
    let w = (ui.width - 60) / 2;
    Rect {
        x: 20 + i * (w + 20),
        y: ui.body().y + ui.body().h - 66,
        w,
        h: 52,
    }
}

impl Store {
    /// Read a file or web address into the buffer and return its length.
    fn read_into(&mut self, address: &str, limit: usize) -> Result<usize, &'static str> {
        let buffer = &mut self.buffer[..limit];
        if is_web(address) {
            let r = http::get(self.screen, address, buffer).map_err(|e| e.describe())?;
            return if r.status == 200 {
                Ok(r.len)
            } else {
                Err("the server does not have it")
            };
        }
        let (mut len, mut whole) = (0, true);
        io::read_file(self.files, address, |piece| {
            let n = piece.len().min(buffer.len() - len);
            buffer[len..len + n].copy_from_slice(&piece[..n]);
            len += n;
            whole &= n == piece.len();
        })
        .map_err(io::describe)?;
        if whole { Ok(len) } else { Err("too large") }
    }

    fn say(&mut self, args: core::fmt::Arguments) {
        self.message = Text::of(args);
        println!("store: {args}");
    }

    fn refresh(&mut self) {
        self.items = [None; LISTED];
        self.offer = None;
        let source = self.source;
        match self.read_into(source.as_str(), CATALOG) {
            Ok(len) => {
                let text = core::str::from_utf8(&self.buffer[..len]).unwrap_or("");
                let mut found = 0;
                for item in text.lines().filter_map(Item::parse).take(LISTED) {
                    self.items[found] = Some(item);
                    found += 1;
                }
                self.say(format_args!("{found} apps in the catalog"));
            }
            Err(why) => self.say(format_args!("{why}")),
        }
    }

    /// Fetch the package of `item` and check that it is what the catalog said.
    fn download(&mut self, item: Item) {
        let address = if is_web(self.source.as_str()) {
            http::join(self.source.as_str(), item.location.as_str())
        } else {
            Some(item.location)
        };
        let Some(address) = address else {
            self.say(format_args!("bad address in the catalog"));
            return;
        };
        let len = match self.read_into(address.as_str(), BUFFER) {
            Ok(len) => len,
            Err(why) => {
                self.say(format_args!("{why}"));
                return;
            }
        };
        let manifest = Manifest::parse(&self.buffer[..len]);
        match manifest {
            Some(m) if m.name() == item.name() && m.version == item.version => {
                self.message = Text::of(format_args!(""));
                println!("store: offering {} version {}", m.name(), m.version);
                self.offer = Some(Offer {
                    item,
                    manifest: m,
                    len,
                });
            }
            _ => self.say(format_args!("not the package the catalog named")),
        }
    }

    fn install_offer(&mut self, offer: Offer) {
        // The buffer still holds what was offered: nothing has been read since.
        if let Err(e) = io::write_file(self.files, DOWNLOAD, &self.buffer[..offer.len]) {
            self.say(format_args!("{}", io::describe(e)));
            return;
        }
        let result = install(self.screen, DOWNLOAD);
        remove(self.files, DOWNLOAD);
        if result == 0 {
            self.say(format_args!("installed {}", offer.item.name()));
        } else {
            self.say(format_args!("{}", io::describe(result)));
        }
    }

    fn installed_version(&self, name: &str) -> Option<u32> {
        let path = Text::of(format_args!("{}{name}", package::DIR));
        let path = core::str::from_utf8(path.get()).ok()?;
        packages::manifest(self.files, path).map(|m| m.version)
    }

    /// Use the address just typed, or go back to the catalog on this machine.
    fn choose(&mut self, typed: Address) {
        let chosen = if typed.as_str().is_empty() {
            remove(self.files, CHOICE);
            Address::new(BUILT_IN)
        } else {
            let mut full = Address::new("http://").unwrap_or_default();
            let address = if is_web(typed.as_str()) {
                Some(typed)
            } else {
                full.push(typed.as_str()).then_some(full)
            };
            if let Some(a) = address
                && let Err(e) = io::write_file(self.files, CHOICE, a.as_str().as_bytes())
            {
                self.say(format_args!("{}", io::describe(e)));
            }
            address
        };
        if let Some(chosen) = chosen {
            self.source = chosen;
            println!("store: catalog {}", chosen.as_str());
            self.refresh();
        }
    }
}

impl Screen for Store {
    fn title(&self) -> &'static [u8] {
        b"EXILE STORE"
    }

    fn draw(&mut self, ui: &mut Ui) {
        let fits = (ui.width - 40) / (CELL * 2);
        ui.line(0, ui::GREY, self.message.get());
        if let Some(typed) = self.typing {
            let text = typed.as_str().as_bytes();
            ui.line(1, ui::WHITE, b"CATALOG ADDRESS, THEN ENTER");
            ui.line(2, ui::ACCENT, &text[text.len().saturating_sub(fits)..]);
            ui.line(3, ui::GREY, b"EMPTY FOR THE BUILT-IN ONE");
            ui::keyboard(ui, ui::keyboard_area(ui), self.shift);
            return;
        }
        if let Some(offer) = self.offer {
            ui.line(2, ui::WHITE, offer.item.label.get());
            ui.line(3, ui::GREY, offer.item.summary.get());
            let v = Text::of(format_args!("VERSION {}", offer.manifest.version));
            ui.line(4, ui::GREY, v.get());
            ui.line(6, ui::WHITE, b"IT MAY USE THE SCREEN AND:");
            let mut at = 7;
            for what in packages::describe_permissions(offer.manifest.permissions)
                .into_iter()
                .flatten()
            {
                ui.line(at, ui::ACCENT, what.as_bytes());
                at += 1;
            }
            if at == 7 {
                ui.line(at, ui::ACCENT, b"NOTHING ELSE");
            }
            if info(INFO_SIGNED_APPS) == 0 {
                ui.line(11, ui::GREY, b"WHO MADE IT IS NOT CHECKED");
            }
            ui.button(answer(ui, 0), ui::ACCENT, b"INSTALL", 2);
            ui.button(answer(ui, 1), ui::PANEL, b"CANCEL", 2);
            return;
        }
        for (i, item) in self.items.iter().flatten().enumerate() {
            let r = row(ui, i);
            ui.canvas.rect(r.x, r.y, r.w, r.h, ui::PANEL);
            ui.canvas
                .text(r.x + 12, r.y + 12, 2, ui::WHITE, item.label.get());
            let state = match self.installed_version(item.name()) {
                Some(v) if v >= item.version => "INSTALLED",
                Some(_) => "UPDATE",
                None => "GET",
            };
            let x = r.x + r.w - 12 - state.len() * CELL * 2;
            ui.canvas.text(x, r.y + 12, 2, ui::ACCENT, state.as_bytes());
            let summary = item.summary.get();
            let shown = &summary[..summary.len().min((r.w - 24) / (CELL * 2))];
            ui.canvas.text(r.x + 12, r.y + 44, 2, ui::GREY, shown);
        }
        ui.button(answer(ui, 0), ui::PANEL, b"SOURCE", 2);
        ui.button(answer(ui, 1), ui::PANEL, b"REFRESH", 2);
    }

    fn button_at(&self, ui: &Ui, x: usize, y: usize) -> Option<Rect> {
        if self.typing.is_some() {
            return ui::key_at(ui::keyboard_area(ui), x, y, self.shift);
        }
        let rows = if self.offer.is_some() {
            0
        } else {
            self.items.iter().flatten().count()
        };
        (0..2)
            .map(|i| answer(ui, i))
            .chain((0..rows).map(|i| row(ui, i)))
            .find(|r| r.contains(x, y))
    }

    fn press(&mut self, ui: &mut Ui, pressed: Rect) {
        if let Some(mut typed) = self.typing {
            let area = ui::keyboard_area(ui);
            let Some(k) = ui::key_of(area, pressed, self.shift).and_then(|k| self.shift.tap(k))
            else {
                return;
            };
            match k {
                edit::ENTER => {
                    self.typing = None;
                    self.choose(typed);
                    return;
                }
                edit::DELETE => typed.pop(),
                edit::SPACE => {}
                _ => {
                    let one = [k];
                    typed.push(core::str::from_utf8(&one).unwrap_or(""));
                }
            }
            self.typing = Some(typed);
        } else if let Some(offer) = self.offer {
            if pressed == answer(ui, 0) {
                self.offer = None;
                self.install_offer(offer);
            } else if pressed == answer(ui, 1) {
                self.offer = None;
            }
        } else if pressed == answer(ui, 0) {
            self.typing = Some(Address::default());
        } else if pressed == answer(ui, 1) {
            self.refresh();
        } else if let Some(i) = (0..LISTED).find(|&i| row(ui, i) == pressed)
            && let Some(item) = self.items[i]
        {
            if self
                .installed_version(item.name())
                .is_some_and(|v| v >= item.version)
            {
                self.say(format_args!("already installed; remove it in SYSTEM"));
            } else {
                self.message = Text::of(format_args!("DOWNLOADING"));
                ui.repaint(self);
                self.download(item);
            }
        }
    }
}

fn main(count: usize) -> usize {
    let Some([screen, files]) = grants(count) else {
        return 2;
    };
    let Some(mut ui) = Ui::open(screen) else {
        return 1;
    };
    let Ok(memory) = map(BUFFER.div_ceil(4096)) else {
        println!("store: not enough memory");
        return 1;
    };
    // SAFETY: freshly mapped, large enough, never unmapped and used only through this.
    let buffer = unsafe { core::slice::from_raw_parts_mut(memory, BUFFER) };
    let mut saved = [0u8; http::ADDRESS_MAX];
    let mut len = 0;
    let _ = io::read_file(files, CHOICE, |piece| {
        let n = piece.len().min(saved.len() - len);
        saved[len..len + n].copy_from_slice(&piece[..n]);
        len += n;
    });
    let source = core::str::from_utf8(&saved[..len])
        .ok()
        .filter(|s| is_web(s))
        .and_then(Address::new)
        .or_else(|| Address::new(BUILT_IN))
        .unwrap_or_default();
    let mut store = Store {
        screen,
        files,
        buffer,
        source,
        items: [None; LISTED],
        offer: None,
        typing: None,
        shift: Shift::Off,
        message: Text::of(format_args!("")),
    };
    store.refresh();
    println!("store: ready");
    ui::run(&mut ui, &mut store, false);
    0
}

entry!(main);

#[cfg(not(target_os = "none"))]
fn main() {}
