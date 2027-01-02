//! EXILE Launcher: shows the apps, finds them by name, works out sums, starts an app as
//! its own process with only the permissions it needs, and comes back when it ends.
//! With a PIN set, it also locks the screen: at start-up, on LOCK, and when left alone.
#![cfg_attr(target_os = "none", no_std, no_main)]
use libos::calc::Calc;
use libos::contacts;
use libos::edit::{self, Shift};
use libos::gfx::{CELL, Rect};
use libos::http::Address;
use libos::package::{self, MAX_INSTALLED, PERM_DATA, PERM_FILES, PERM_NET};
use libos::packages;
use libos::pinpad::{self, Pin};
use libos::settings;
use libos::touch::Phase;
use libos::ui::{self, Screen, TOP, Text, Ui};
use libos::*;

/// The permissions `init` granted: the whole filesystem and the screen.
#[derive(Clone, Copy)]
struct Held {
    fs: usize,
    display: usize,
}

/// What an app may touch besides the screen.
#[derive(Clone, Copy)]
enum Needs {
    Nothing,
    /// The file manager: listing, reading and changing files. It cannot pass that on.
    AllFiles,
    /// Named files, read and write; nothing else on the disk.
    Files(&'static [&'static str]),
    /// SETTINGS: its file, and changing the screen lock's PIN.
    Settings,
    /// Seeing every process, reading the system log, installing and removing apps,
    /// restarting and powering off.
    System,
    /// The web browser: the network, the files to read, and its bookmarks.
    Browser,
    /// The store: installing apps, the network and the files.
    Store,
    /// Guardian: managing permissions, and the files to read.
    Guardian,
    /// PHONE and MESSAGES: the modem, and the contacts to read.
    Calling,
    /// CONTACTS: the contacts file.
    Contacts,
    /// An installed package: what its manifest asks for (`PERM_*`).
    Package(u32),
}

#[derive(Clone, Copy)]
struct App {
    name: &'static str,
    path: &'static str,
    colour: u32,
    needs: Needs,
}

/// An installed package. Its texts are kept here, as long as it is shown.
#[derive(Clone, Copy)]
struct Installed {
    manifest: package::Manifest,
    path: [u8; NAME_MAX],
    path_len: usize,
}

impl Installed {
    fn path(&self) -> &str {
        core::str::from_utf8(&self.path[..self.path_len]).unwrap_or("")
    }
}

/// The installed packages, in name order as the disk lists them.
fn installed(fs: usize) -> [Option<Installed>; MAX_INSTALLED] {
    let mut found = [None; MAX_INSTALLED];
    let mut count = 0;
    packages::each_file(fs, |name| {
        if count == MAX_INSTALLED || !name.starts_with(package::DIR) || name.ends_with(".new") {
            return;
        }
        let Some(manifest) = packages::manifest(fs, name) else {
            return;
        };
        // The system's apps already have their places.
        if manifest.is_system() {
            return;
        }
        let mut path = [0; NAME_MAX];
        path[..name.len()].copy_from_slice(name.as_bytes());
        found[count] = Some(Installed {
            manifest,
            path,
            path_len: name.len(),
        });
        count += 1;
    });
    found
}

const APPS: [App; 14] = [
    App {
        name: "ABOUT",
        path: "sys/pkg/about",
        colour: 0x002f_80ed,
        needs: Needs::Nothing,
    },
    App {
        name: "FILES",
        path: "sys/pkg/files",
        colour: 0x0027_ae60,
        needs: Needs::AllFiles,
    },
    App {
        name: "CALC",
        path: "sys/pkg/calc",
        colour: 0x00f2_994a,
        needs: Needs::Nothing,
    },
    App {
        name: "PAINT",
        path: "sys/pkg/paint",
        colour: 0x00eb_5757,
        needs: Needs::Nothing,
    },
    App {
        name: "NOTES",
        path: "sys/pkg/notes",
        colour: 0x009b_51e0,
        needs: Needs::Files(&["home/note", "home/note2", "home/note3"]),
    },
    App {
        name: "CLOCK",
        path: "sys/pkg/clock",
        colour: 0x0014_9e9e,
        needs: Needs::Nothing,
    },
    App {
        name: "SETTINGS",
        path: "sys/pkg/settings",
        colour: 0x0060_6a80,
        needs: Needs::Settings,
    },
    App {
        name: "SYSTEM",
        path: "sys/pkg/system",
        colour: 0x008d_6e63,
        needs: Needs::System,
    },
    App {
        name: "BRIDGELINE",
        path: "sys/pkg/bridgeline",
        colour: 0x0000_a8c6,
        needs: Needs::Browser,
    },
    App {
        name: "STORE",
        path: "sys/pkg/store",
        colour: 0x00c2_3b93,
        needs: Needs::Store,
    },
    App {
        name: "GUARDIAN",
        path: "sys/pkg/guardian",
        colour: 0x0033_7a3a,
        needs: Needs::Guardian,
    },
    App {
        name: "PHONE",
        path: "sys/pkg/phone",
        colour: 0x0016_a34a,
        needs: Needs::Calling,
    },
    App {
        name: "MESSAGES",
        path: "sys/pkg/messages",
        colour: 0x0025_63eb,
        needs: Needs::Calling,
    },
    App {
        name: "CONTACTS",
        path: "sys/pkg/contacts",
        colour: 0x00b4_5309,
        needs: Needs::Contacts,
    },
];

/// The screen's rights for an app that asks for the network: without them if Guardian
/// keeps it off.
fn screen_rights(fs: usize, name: &str) -> u32 {
    let all = RIGHT_READ | RIGHT_WRITE;
    if packages::blocked(fs, name) {
        println!("launcher: {name} is kept off the network");
        all
    } else {
        all | RIGHT_NET
    }
}

/// The lock screen, while it is up.
#[derive(Clone, Copy, Default)]
struct Lock {
    pin: Pin,
    message: &'static [u8],
    /// Seconds still to wait after too many wrong PINs.
    wait: usize,
}

/// The home screen locks itself after this many ticks without a touch.
const IDLE: usize = 60 * 100;

/// Its presence says the welcome screen has been finished with.
const SETUP_DONE: &str = "home/setup";

/// Where SETTINGS is in `APPS`.
const SETTINGS_APP: usize = 6;

/// The two buttons of the welcome screen.
fn setup_button(ui: &Ui, i: usize) -> Rect {
    Rect {
        x: 20,
        y: TOP + 300 + i * 80,
        w: ui.width - 40,
        h: 60,
    }
}

struct Home {
    /// The welcome screen of a new or erased phone is up.
    setup: bool,
    held: Held,
    locked: Option<Lock>,
    /// A PIN is set (or its record is damaged, which locks as well).
    has_pin: bool,
    /// When the screen was last touched, in ticks.
    touched: usize,
    installed: [Option<Installed>; MAX_INSTALLED],
    /// Why the last app ended, if it did not end properly.
    notice: Option<(Text, &'static str)>,
    /// What is being looked for, while searching.
    query: Option<Address>,
    shift: Shift,
}

impl Home {
    fn count(&self) -> usize {
        APPS.len() + self.installed.iter().flatten().count()
    }

    /// The places of the apps whose name matches what is typed.
    fn found(&self) -> ([usize; FOUND], usize) {
        let mut found = [0; FOUND];
        let mut count = 0;
        let query = self.query.unwrap_or_default();
        for i in 0..self.count() {
            let name = self.look(i).map_or("", |a| a.0);
            if count < FOUND && matches(name.as_bytes(), query.as_str().as_bytes()) {
                found[count] = i;
                count += 1;
            }
        }
        (found, count)
    }

    fn draw_search(&self, ui: &mut Ui) {
        let query = self.query.unwrap_or_default();
        let text = query.as_str().as_bytes();
        let fits = (ui.width - 180) / (CELL * 2);
        let shown = &text[text.len().saturating_sub(fits)..];
        ui.canvas.text(20, TOP + 18, 2, ui::WHITE, shown);
        ui.button(close_search(ui), ui::PANEL, b"CLOSE", 2);
        let (found, count) = self.found();
        for (row, &i) in found[..count].iter().enumerate() {
            if let Some((name, colour)) = self.look(i) {
                ui.button(found_row(ui, row), colour, name.as_bytes(), 2);
            }
        }
        let mut row = count;
        if let Some(answer) = sum(query.as_str()) {
            let r = found_row(ui, row);
            ui.canvas.text(r.x, r.y + 14, 2, ui::ACCENT, answer.get());
            row += 1;
        }
        // Files are named but not opened from here: FILES does that.
        packages::each_file(self.held.fs, |name| {
            if row < FOUND && !name.starts_with("sys/") && matches(name.as_bytes(), text) {
                let line = Text::of(format_args!("FILE {name}"));
                let r = found_row(ui, row);
                let fits = r.w / (CELL * 2);
                let line = line.get();
                ui.canvas
                    .text(r.x, r.y + 14, 2, ui::GREY, &line[..line.len().min(fits)]);
                row += 1;
            }
        });
        ui::keyboard(ui, ui::keyboard_area(ui), self.shift);
    }

    fn lock(&mut self) {
        self.locked = Some(Lock {
            wait: pin_wait(self.held.display).max(0) as usize,
            ..Lock::default()
        });
        // Nothing of what was going on is left on show.
        self.query = None;
        self.notice = None;
        println!("launcher: locked");
    }

    fn unlock(&mut self) {
        self.locked = None;
        self.touched = ticks();
        println!("launcher: unlocked");
    }

    fn draw_lock(&self, ui: &mut Ui, lock: &Lock) {
        let waiting = Text::of(format_args!("WAIT {} SECONDS", lock.wait));
        let message = if pin_status(self.held.display) < 0 {
            b"LOCK DAMAGED: USE CONSOLE"
        } else if lock.wait > 0 {
            waiting.get()
        } else {
            lock.message
        };
        pinpad::draw(ui, b"ENTER PIN", message, &lock.pin);
    }

    /// A key of the lock screen's pad.
    fn key(&mut self, i: usize) {
        let Some(mut lock) = self.locked else {
            return;
        };
        if lock.pin.tap(i) {
            let result = pin_check(self.held.display, lock.pin.get());
            lock.pin.clear();
            if result == 0 {
                self.unlock();
                return;
            }
            if result == E_AGAIN {
                println!("launcher: too soon to try a PIN");
            }
            lock.message = match result {
                E_PERM => b"WRONG PIN",
                E_AGAIN => b"TOO SOON",
                _ => b"CANNOT CHECK THE PIN",
            };
            lock.wait = pin_wait(self.held.display).max(0) as usize;
            if result == E_AGAIN {
                println!("launcher: too soon to try a PIN");
            }
        }
        self.locked = Some(lock);
    }

    /// Start the app in place `i` and note how it ended.
    fn launch_app(&mut self, ui: &Ui, i: usize) {
        let outcome = if let Some(app) = APPS.get(i) {
            start(self.held, app, ui.home_button())
                .map_err(|why| (Text::of(format_args!("{}", app.name)), why))
        } else {
            let Some(p) = self.installed[i - APPS.len()] else {
                return;
            };
            let app = App {
                name: "APP",
                path: "",
                colour: p.manifest.colour,
                needs: Needs::Package(p.manifest.permissions),
            };
            let label = Text::of(format_args!("{}", p.manifest.label()));
            start_at(
                self.held,
                &app,
                p.path(),
                p.manifest.label(),
                ui.home_button(),
            )
            .map_err(|why| (label, why))
        };
        self.notice = outcome.err();
        // SETTINGS may have set or removed the PIN.
        self.has_pin = pin_status(self.held.display) != 0;
        self.touched = ticks();
        // SYSTEM or the store may have installed or removed something.
        self.installed = installed(self.held.fs);
    }

    /// The label and colour of the app in place `i`.
    fn look(&self, i: usize) -> Option<(&str, u32)> {
        match APPS.get(i) {
            Some(app) => Some((app.name, app.colour)),
            None => {
                let p = self.installed.get(i - APPS.len())?.as_ref()?;
                Some((p.manifest.label(), p.manifest.colour))
            }
        }
    }
}

/// Room above the icons for the search bar.
const SEARCH: usize = 48;
/// Most things a search lists.
const FOUND: usize = 5;

/// Place `i` of `count`, three to a row.
fn icon(ui: &Ui, i: usize, count: usize) -> Rect {
    let body = ui.body().h - SEARCH;
    let rows = count.div_ceil(3).max(3);
    // Room under each icon for its name.
    let side = (ui.width / 4).min((body - rows * 36) / rows);
    let gap = (ui.width - 3 * side) / 4;
    let down = gap.min((body - rows * side) / (rows + 1));
    Rect {
        x: gap + (i % 3) * (side + gap),
        y: TOP + SEARCH + down + (i / 3) * (side + down),
        w: side,
        h: side,
    }
}

/// With a PIN set, LOCK stands to its right.
fn search_bar(ui: &Ui, has_pin: bool) -> Rect {
    let lock = if has_pin { lock_button(ui).w + 10 } else { 0 };
    Rect {
        x: 20,
        y: TOP + 6,
        w: ui.width - 40 - lock,
        h: 36,
    }
}

fn lock_button(ui: &Ui) -> Rect {
    Rect {
        x: ui.width - 120,
        y: TOP + 6,
        w: 100,
        h: 36,
    }
}

fn close_search(ui: &Ui) -> Rect {
    Rect {
        x: ui.width - 140,
        y: TOP + 6,
        w: 120,
        h: 40,
    }
}

/// Result `i` of a search.
fn found_row(ui: &Ui, i: usize) -> Rect {
    Rect {
        x: 20,
        y: TOP + 110 + i * 50,
        w: ui.width - 40,
        h: 42,
    }
}

/// The result of a sum such as `12*3+4`, worked from left to right.
fn sum(query: &str) -> Option<Text> {
    let digits = query.bytes().any(|b| b.is_ascii_digit());
    let signs = query.bytes().skip(1).any(|b| b"+-*/".contains(&b));
    let only = query.bytes().all(|b| b"0123456789+-*/=".contains(&b));
    if !(digits && signs && only) {
        return None;
    }
    let mut calc = Calc::default();
    for k in query.bytes().filter(|&b| b != b'=').chain(*b"=") {
        calc.key(k);
    }
    let mut out = [0; 16];
    let shown = core::str::from_utf8(calc.show(&mut out)).unwrap_or("");
    Some(Text::of(format_args!("= {shown}")))
}

/// True if `name` contains `query`, whatever the case of the letters.
fn matches(name: &[u8], query: &[u8]) -> bool {
    !query.is_empty()
        && name
            .windows(query.len())
            .any(|w| w.eq_ignore_ascii_case(query))
}

fn apply_settings(held: Held) {
    if !settings::apply(held.fs, held.display) {
        println!("launcher: FAIL could not set the clock style");
    }
}

/// Start an installed package with the screen, then its own file if it asked for one, then
/// all files if it asked for those.
fn start_package(held: Held, path: &str, permissions: u32) -> Result<isize, &'static str> {
    let all = RIGHT_READ | RIGHT_WRITE;
    let name = path.strip_prefix(package::DIR).unwrap_or(path);
    let screen = if permissions & PERM_NET != 0 {
        screen_rights(held.fs, name)
    } else {
        all
    };
    let mut grants = [(held.display, screen); 3];
    let mut count = 1;
    let mut file = -1;
    if permissions & PERM_DATA != 0 {
        let data = Text::of(format_args!("{}{name}", package::DATA_DIR));
        let data = core::str::from_utf8(data.get()).unwrap_or("");
        file = open(held.fs, data, OPEN_CREATE | OPEN_WRITE);
        if file < 0 {
            return Err("COULD NOT OPEN ITS FILE");
        }
        grants[count] = (file as usize, all);
        count += 1;
    }
    if permissions & PERM_FILES != 0 {
        grants[count] = (held.fs, all);
        count += 1;
    }
    let pid = launch(held.fs, path, &grants[..count]);
    if file >= 0 {
        close(file as usize);
    }
    Ok(pid)
}

/// Start the app and wait until it ends.
fn start(held: Held, app: &App, home: Rect) -> Result<(), &'static str> {
    start_at(held, app, app.path, app.name, home)
}

fn start_at(held: Held, app: &App, path: &str, name: &str, home: Rect) -> Result<(), &'static str> {
    let Held { fs, display } = held;
    let all = RIGHT_READ | RIGHT_WRITE;
    let screen = (display, all);
    let pid = match app.needs {
        Needs::Nothing => launch(fs, app.path, &[screen]),
        Needs::AllFiles => launch(fs, app.path, &[screen, (fs, all)]),
        Needs::Files(names) => {
            // The screen and up to three files: what one program can be handed.
            let mut grants = [screen; 4];
            let mut count = 1;
            for name in names {
                let file = open(fs, name, OPEN_CREATE | OPEN_WRITE);
                if file < 0 {
                    break;
                }
                grants[count] = (file as usize, all);
                count += 1;
            }
            let pid = if count == names.len() + 1 {
                launch(fs, app.path, &grants[..count])
            } else {
                -1
            };
            for &(file, _) in &grants[1..count] {
                close(file);
            }
            if count != names.len() + 1 {
                return Err("COULD NOT OPEN ITS FILE");
            }
            pid
        }
        Needs::Settings => {
            let file = open(fs, settings::PATH, OPEN_CREATE | OPEN_WRITE);
            if file < 0 {
                return Err("COULD NOT OPEN ITS FILE");
            }
            let grants = [(display, all | RIGHT_LOCK), (file as usize, all)];
            let pid = launch(fs, app.path, &grants);
            close(file as usize);
            pid
        }
        Needs::Calling | Needs::Contacts => {
            let file = open(fs, contacts::PATH, OPEN_CREATE | OPEN_WRITE);
            if file < 0 {
                return Err("COULD NOT OPEN ITS FILE");
            }
            let grants = if matches!(app.needs, Needs::Calling) {
                [(display, all | RIGHT_PHONE), (file as usize, RIGHT_READ)]
            } else {
                [screen, (file as usize, all)]
            };
            let pid = launch(fs, app.path, &grants);
            close(file as usize);
            pid
        }
        Needs::System => {
            let file = open(fs, log::PATH, OPEN_CREATE);
            if file < 0 {
                return Err("COULD NOT OPEN ITS FILE");
            }
            let grants = [
                (display, all | RIGHT_SYSTEM),
                (file as usize, RIGHT_READ),
                // To look for packages. It cannot change files itself.
                (fs, RIGHT_READ),
            ];
            let pid = launch(fs, app.path, &grants);
            close(file as usize);
            pid
        }
        Needs::Browser => {
            let bookmarks = open(fs, "home/bookmarks", OPEN_CREATE | OPEN_WRITE);
            if bookmarks < 0 {
                return Err("COULD NOT OPEN ITS FILE");
            }
            let grants = [
                (display, screen_rights(fs, "bridgeline")),
                (fs, RIGHT_READ),
                (bookmarks as usize, all),
            ];
            let pid = launch(fs, app.path, &grants);
            close(bookmarks as usize);
            pid
        }
        Needs::Store => launch(
            fs,
            app.path,
            &[
                (display, screen_rights(fs, "store") | RIGHT_SYSTEM),
                (fs, all),
            ],
        ),
        Needs::Guardian => launch(
            fs,
            app.path,
            &[(display, all | RIGHT_SYSTEM), (fs, RIGHT_READ)],
        ),
        Needs::Package(permissions) => start_package(held, path, permissions)?,
    };
    if pid < 0 {
        return Err("COULD NOT START");
    }
    println!("launcher: started {name} pid {pid}");
    let status = watch(display, home, name, pid as usize);
    // What was tapped on a frozen app was not meant for the home screen.
    while next_touch(display).is_some() {}
    println!("launcher: {name} ended with {status}");
    apply_settings(held);
    if status != 0 {
        log::event(fs, format_args!("{name} ended with {status}"));
    }
    match status {
        0 => Ok(()),
        s if s == STATUS_KILLED as isize => Err("WAS CLOSED"),
        _ => Err("STOPPED UNEXPECTEDLY"),
    }
}

/// Wait for the app to end, closing it if HOME is held and it does not leave by itself.
fn watch(display: usize, home: Rect, name: &str, pid: usize) -> isize {
    let mut closing = false;
    loop {
        let status = try_wait(pid);
        if status != E_AGAIN {
            return status;
        }
        if !closing && held(display, home) >= ui::HOLD_CLOSE {
            println!("launcher: {name} is not responding, closing it");
            closing = kill(pid) == 0;
        }
        sleep(5);
    }
}

impl Screen for Home {
    fn title(&self) -> &'static [u8] {
        if self.locked.is_some() {
            b"LOCKED"
        } else {
            b"EXILE"
        }
    }

    fn draw(&mut self, ui: &mut Ui) {
        if let Some(lock) = self.locked {
            self.draw_lock(ui, &lock);
            return;
        }
        if self.setup {
            ui.line(1, ui::ACCENT, b"WELCOME TO VOID OS");
            ui.line(3, ui::WHITE, b"SET YOUR TIME ZONE AND");
            ui.line(4, ui::WHITE, b"A PIN, OR START NOW.");
            ui.line(5, ui::GREY, b"SETTINGS HAS THEM LATER.");
            ui.button(setup_button(ui, 0), ui::PANEL, b"SET TIME AND PIN", 2);
            ui.button(setup_button(ui, 1), ui::ACCENT, b"START", 2);
            return;
        }
        if self.query.is_some() {
            self.draw_search(ui);
            return;
        }
        let count = self.count();
        for i in 0..count {
            let Some((name, colour)) = self.look(i) else {
                continue;
            };
            let r = icon(ui, i, count);
            ui.button(r, colour, &name.as_bytes()[..1], 7);
            let under = Rect {
                y: r.y + r.h + 4,
                h: 24,
                ..r
            };
            ui.canvas.label(under, 2, ui::WHITE, name.as_bytes());
        }
        // Where the search bar is: news of the last app takes its place, and tapping
        // either starts a search.
        if let Some((name, why)) = &self.notice {
            let name = core::str::from_utf8(name.get()).unwrap_or("");
            let text = Text::of(format_args!("{name} {why}"));
            ui.button(search_bar(ui, self.has_pin), 0x0080_2030, text.get(), 2);
        } else {
            ui.button(search_bar(ui, self.has_pin), ui::PANEL, b"SEARCH", 2);
        }
        if self.has_pin {
            ui.button(lock_button(ui), ui::PANEL, b"LOCK", 2);
        }
    }

    fn button_at(&self, ui: &Ui, x: usize, y: usize) -> Option<Rect> {
        if self.locked.is_some() {
            return pinpad::key_at(ui, x, y).map(|i| pinpad::key(ui, i));
        }
        if self.setup {
            return (0..2)
                .map(|i| setup_button(ui, i))
                .find(|r| r.contains(x, y));
        }
        if self.query.is_some() {
            let rows = self.found().1;
            return (0..rows)
                .map(|i| found_row(ui, i))
                .chain([close_search(ui)])
                .find(|r| r.contains(x, y))
                .or_else(|| ui::key_at(ui::keyboard_area(ui), x, y, self.shift));
        }
        (0..self.count())
            .map(|i| icon(ui, i, self.count()))
            .chain([search_bar(ui, self.has_pin)])
            .chain(self.has_pin.then(|| lock_button(ui)))
            .find(|r| r.contains(x, y))
    }

    fn press(&mut self, ui: &mut Ui, button: Rect) {
        self.touched = ticks();
        if self.locked.is_some() {
            if let Some(i) = pinpad::key_of(ui, button) {
                self.key(i);
            }
            return;
        }
        if self.setup {
            if button == setup_button(ui, 0) {
                self.launch_app(ui, SETTINGS_APP);
            } else if button == setup_button(ui, 1) {
                let file = open(self.held.fs, SETUP_DONE, OPEN_CREATE | OPEN_WRITE);
                if file >= 0 {
                    close(file as usize);
                }
                // A full disk must not trap anyone on this screen.
                self.setup = false;
                println!("launcher: setup finished");
            }
            return;
        }
        let Some(mut query) = self.query else {
            if self.has_pin && button == lock_button(ui) {
                self.lock();
                return;
            }
            if button == search_bar(ui, self.has_pin) {
                self.query = Some(Address::default());
                println!("launcher: searching");
                return;
            }
            let count = self.count();
            if let Some(i) = (0..count).find(|&i| icon(ui, i, count) == button) {
                self.launch_app(ui, i);
            }
            return;
        };
        if button == close_search(ui) {
            self.query = None;
            return;
        }
        let (found, count) = self.found();
        if let Some(row) = (0..count).find(|&i| found_row(ui, i) == button) {
            self.query = None;
            self.launch_app(ui, found[row]);
            return;
        }
        let area = ui::keyboard_area(ui);
        let Some(k) = ui::key_of(area, button, self.shift).and_then(|k| self.shift.tap(k)) else {
            return;
        };
        match k {
            edit::ENTER if count > 0 => {
                self.query = None;
                self.launch_app(ui, found[0]);
                return;
            }
            edit::DELETE => query.pop(),
            edit::ENTER | edit::SPACE => {}
            _ => {
                let one = [k];
                query.push(core::str::from_utf8(&one).unwrap_or(""));
            }
        }
        self.query = Some(query);
    }

    fn drag(&mut self, _ui: &mut Ui, _phase: Phase, _x: usize, _y: usize) {
        self.touched = ticks();
    }

    fn tick(&mut self, ui: &mut Ui) {
        let status = pin_status(self.held.display);
        let had = core::mem::replace(&mut self.has_pin, status != 0);
        if let Some(mut lock) = self.locked {
            // The recovery console can remove a forgotten PIN while this is up.
            if status == 0 {
                self.unlock();
                ui.repaint(self);
                return;
            }
            let wait = pin_wait(self.held.display).max(0) as usize;
            if wait != lock.wait {
                lock.wait = wait;
                lock.message = b"";
                self.locked = Some(lock);
                ui.repaint(self);
            }
        } else if self.has_pin && ticks() - self.touched >= IDLE {
            self.lock();
            ui.repaint(self);
        } else if had != self.has_pin {
            ui.repaint(self);
        }
    }
}

fn main(count: usize) -> usize {
    let Some([fs, display]) = grants(count) else {
        return 2;
    };
    let Some(mut screen) = Ui::open(display) else {
        println!("launcher: no usable screen");
        return 1;
    };
    // The kernel must refuse rectangles off the screen and buffers we do not own.
    let pixels = screen.canvas.pixels().as_ptr();
    let one = Rect {
        x: 0,
        y: 0,
        w: 1,
        h: 1,
    };
    let off = Rect {
        x: screen.width - 1,
        w: 2,
        ..one
    };
    let tall = Rect {
        h: screen.height + 1,
        ..one
    };
    if blit(display, pixels, off) != E_INVAL
        || blit(display, pixels, tall) != E_INVAL
        || blit(display, core::ptr::null(), one) != E_FAULT
        || blit(display, 0x4008_0000 as *const u32, one) != E_FAULT
    {
        println!("launcher: FAIL the kernel accepted a bad blit");
        return 1;
    }
    apply_settings(Held { fs, display });
    let has_pin = pin_status(display) != 0;
    // A phone with a PIN has plainly been set up.
    let seen = open(fs, SETUP_DONE, 0);
    if seen >= 0 {
        close(seen as usize);
    }
    let setup = seen < 0 && !has_pin;
    if setup {
        println!("launcher: first boot");
    }
    println!("launcher: ready");
    let mut home = Home {
        setup,
        held: Held { fs, display },
        locked: None,
        has_pin,
        touched: ticks(),
        installed: installed(fs),
        notice: None,
        query: None,
        shift: Shift::Off,
    };
    if has_pin {
        home.lock();
    }
    ui::run(&mut screen, &mut home, true);
    0
}

entry!(main);

#[cfg(not(target_os = "none"))]
fn main() {}
