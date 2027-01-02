//! Guardian: what each app that can reach the network or was installed may access, a check
//! that installed packages are undamaged, and a switch that keeps an app off the network.
//! It is given the screen with the right to manage the system, and the files to read.
#![cfg_attr(target_os = "none", no_std, no_main)]
use libos::gfx::Rect;
use libos::net;
use libos::package::{self, MAX_INSTALLED, PERM_NET};
use libos::packages;
use libos::ui::{self, Screen, TOP, Text, Ui};
use libos::*;

/// Built-in apps that are handed the network.
const BUILT_IN: [&str; 2] = ["bridgeline", "store"];
const LISTED: usize = BUILT_IN.len() + MAX_INSTALLED;

#[derive(Clone, Copy)]
struct Entry {
    name: Text,
    permissions: u32,
    installed: bool,
    blocked: bool,
}

impl Entry {
    fn name(&self) -> &str {
        core::str::from_utf8(self.name.get()).unwrap_or("")
    }
    fn networked(&self) -> bool {
        !self.installed || self.permissions & PERM_NET != 0
    }
}

struct Guardian {
    screen: usize,
    files: usize,
    entries: [Option<Entry>; LISTED],
    chosen: Option<usize>,
    result: Text,
}

fn entries(files: usize) -> [Option<Entry>; LISTED] {
    let mut found = [None; LISTED];
    let mut count = 0;
    let mut add = |name: &str, permissions, installed| {
        if count < LISTED {
            found[count] = Some(Entry {
                name: Text::of(format_args!("{name}")),
                permissions,
                installed,
                blocked: packages::blocked(files, name),
            });
            count += 1;
        }
    };
    for name in BUILT_IN {
        add(name, PERM_NET, false);
    }
    packages::each_file(files, |path| {
        if path.starts_with(package::DIR)
            && !path.ends_with(".new")
            && let Some(m) = packages::manifest(files, path)
            && !m.is_system()
        {
            add(m.name(), m.permissions, true);
        }
    });
    found
}

fn row(ui: &Ui, i: usize) -> Rect {
    Rect {
        x: 20,
        y: TOP + 130 + i * 62,
        w: ui.width - 40,
        h: 54,
    }
}

/// VERIFY, the network switch, then BACK.
fn action(ui: &Ui, i: usize) -> Rect {
    Rect {
        x: 20,
        y: TOP + 310 + i * 72,
        w: ui.width - 40,
        h: 56,
    }
}

impl Guardian {
    fn say(&mut self, args: core::fmt::Arguments) {
        self.result = Text::of(args);
        println!("guardian: {args}");
    }

    fn verify(&mut self, e: Entry) {
        match guard(self.screen, GUARD_VERIFY, e.name()) {
            0 if info(INFO_SIGNED_APPS) == 0 => self.say(format_args!("{} is undamaged", e.name())),
            0 => self.say(format_args!("{} is signed and undamaged", e.name())),
            r => self.say(format_args!("{} FAILED: {}", e.name(), io::describe(r))),
        }
    }

    fn switch(&mut self, e: Entry) {
        let what = if e.blocked { GUARD_ALLOW } else { GUARD_BLOCK };
        match guard(self.screen, what, e.name()) {
            0 if e.blocked => self.say(format_args!("{} may use the network", e.name())),
            0 => self.say(format_args!("{} is kept off the network", e.name())),
            r => self.say(format_args!("{}", io::describe(r))),
        }
        self.entries = entries(self.files);
    }
}

impl Screen for Guardian {
    fn title(&self) -> &'static [u8] {
        b"GUARDIAN"
    }

    fn draw(&mut self, ui: &mut Ui) {
        let network = match net::status(self.screen) {
            Ok(s) if s.ip != 0 => Text::of(format_args!("NETWORK {}", net::ip_text(s.ip).as_str())),
            Ok(_) => Text::of(format_args!("NETWORK: NO ADDRESS YET")),
            Err(_) => Text::of(format_args!("NO NETWORK CARD")),
        };
        ui.line(0, ui::GREY, network.get());
        let signed: &[u8] = if info(INFO_SIGNED_APPS) == 0 {
            b"APP SIGNATURES: NOT CHECKED"
        } else {
            b"APP SIGNATURES: CHECKED"
        };
        ui.line(1, ui::GREY, signed);
        ui.line(2, ui::WHITE, self.result.get());
        let Some(e) = self.chosen.and_then(|i| self.entries[i]) else {
            for (i, e) in self.entries.iter().flatten().enumerate() {
                let state = if !e.networked() {
                    "NO NETWORK"
                } else if e.blocked {
                    "BLOCKED"
                } else {
                    "NETWORK"
                };
                let text = Text::of(format_args!("{}: {state}", e.name()));
                ui.button(row(ui, i), ui::PANEL, text.get(), 2);
            }
            return;
        };
        ui.line(3, ui::WHITE, e.name.get());
        if e.installed {
            let mut at = 4;
            for what in packages::describe_permissions(e.permissions)
                .into_iter()
                .flatten()
            {
                ui.line(at, ui::ACCENT, what.as_bytes());
                at += 1;
            }
            if at == 4 {
                ui.line(at, ui::ACCENT, b"THE SCREEN ONLY");
            }
            ui.button(action(ui, 0), ui::PANEL, b"VERIFY", 2);
        } else {
            ui.line(4, ui::ACCENT, b"BUILT IN");
        }
        if e.networked() {
            let label: &[u8] = if e.blocked {
                b"ALLOW NETWORK"
            } else {
                b"BLOCK NETWORK"
            };
            ui.button(action(ui, 1), ui::ACCENT, label, 2);
        }
        ui.button(action(ui, 2), ui::PANEL, b"BACK", 2);
    }

    fn button_at(&self, ui: &Ui, x: usize, y: usize) -> Option<Rect> {
        match self.chosen.and_then(|i| self.entries[i]) {
            None => (0..self.entries.iter().flatten().count())
                .map(|i| row(ui, i))
                .find(|r| r.contains(x, y)),
            Some(e) => [(0, e.installed), (1, e.networked()), (2, true)]
                .into_iter()
                .filter(|a| a.1)
                .map(|a| action(ui, a.0))
                .find(|r| r.contains(x, y)),
        }
    }

    fn press(&mut self, ui: &mut Ui, pressed: Rect) {
        let Some(e) = self.chosen.and_then(|i| self.entries[i]) else {
            self.chosen = (0..LISTED).find(|&i| row(ui, i) == pressed);
            self.result = Text::of(format_args!(""));
            return;
        };
        if pressed == action(ui, 0) {
            self.verify(e);
        } else if pressed == action(ui, 1) {
            self.switch(e);
        } else {
            self.chosen = None;
        }
    }

    fn tick(&mut self, ui: &mut Ui) {
        // The address arrives a moment after starting.
        ui.repaint(self);
    }
}

fn main(count: usize) -> usize {
    let Some([screen, files]) = grants(count) else {
        return 2;
    };
    let Some(mut ui) = Ui::open(screen) else {
        return 1;
    };
    let mut guardian = Guardian {
        screen,
        files,
        entries: entries(files),
        chosen: None,
        result: Text::of(format_args!("")),
    };
    println!("guardian: ready");
    ui::run(&mut ui, &mut guardian, false);
    0
}

entry!(main);

#[cfg(not(target_os = "none"))]
fn main() {}
