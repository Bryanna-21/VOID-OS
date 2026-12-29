//! The launcher: shows the apps, starts one as its own process with only the permissions
//! it needs, and comes back when it ends.
#![cfg_attr(target_os = "none", no_std, no_main)]
use libos::gfx::Rect;
use libos::settings;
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
    /// Seeing every process, reading the system log, restarting and powering off.
    System,
}

struct App {
    name: &'static str,
    path: &'static str,
    colour: u32,
    needs: Needs,
}

const APPS: [App; 8] = [
    App {
        name: "ABOUT",
        path: "sys/about",
        colour: 0x002f_80ed,
        needs: Needs::Nothing,
    },
    App {
        name: "FILES",
        path: "sys/files",
        colour: 0x0027_ae60,
        needs: Needs::AllFiles,
    },
    App {
        name: "CALC",
        path: "sys/calc",
        colour: 0x00f2_994a,
        needs: Needs::Nothing,
    },
    App {
        name: "PAINT",
        path: "sys/paint",
        colour: 0x00eb_5757,
        needs: Needs::Nothing,
    },
    App {
        name: "NOTES",
        path: "sys/notes",
        colour: 0x009b_51e0,
        needs: Needs::Files(&["home/note", "home/note2", "home/note3"]),
    },
    App {
        name: "CLOCK",
        path: "sys/clock",
        colour: 0x0014_9e9e,
        needs: Needs::Nothing,
    },
    App {
        name: "SETTINGS",
        path: "sys/settings",
        colour: 0x0060_6a80,
        needs: Needs::Files(&[settings::PATH]),
    },
    App {
        name: "SYSTEM",
        path: "sys/system",
        colour: 0x008d_6e63,
        needs: Needs::System,
    },
];

struct Home {
    held: Held,
    /// Why the last app ended, if it did not end properly.
    notice: Option<(&'static str, &'static str)>,
}

fn icon(ui: &Ui, i: usize) -> Rect {
    let body = ui.body().h;
    let side = (ui.width / 4).min(body / 4);
    let gap = (ui.width - 3 * side) / 4;
    let down = gap.min((body - 3 * side) / 4);
    Rect {
        x: gap + (i % 3) * (side + gap),
        y: TOP + down + (i / 3) * (side + down),
        w: side,
        h: side,
    }
}

fn apply_settings(held: Held) {
    if !settings::apply(held.fs, held.display) {
        println!("launcher: FAIL could not set the clock style");
    }
}

/// Start the app and wait until it ends.
fn start(held: Held, app: &App, home: Rect) -> Result<(), &'static str> {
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
        Needs::System => {
            let file = open(fs, log::PATH, OPEN_CREATE);
            if file < 0 {
                return Err("COULD NOT OPEN ITS FILE");
            }
            let grants = [(display, all | RIGHT_SYSTEM), (file as usize, RIGHT_READ)];
            let pid = launch(fs, app.path, &grants);
            close(file as usize);
            pid
        }
    };
    if pid < 0 {
        return Err("COULD NOT START");
    }
    println!("launcher: started {} pid {pid}", app.name);
    let status = watch(display, home, app, pid as usize);
    // What was tapped on a frozen app was not meant for the home screen.
    while next_touch(display).is_some() {}
    println!("launcher: {} ended with {status}", app.name);
    apply_settings(held);
    if status != 0 {
        log::event(fs, format_args!("{} ended with {status}", app.name));
    }
    match status {
        0 => Ok(()),
        s if s == STATUS_KILLED as isize => Err("WAS CLOSED"),
        _ => Err("STOPPED UNEXPECTEDLY"),
    }
}

/// Wait for the app to end, closing it if HOME is held and it does not leave by itself.
fn watch(display: usize, home: Rect, app: &App, pid: usize) -> isize {
    let mut closing = false;
    loop {
        let status = try_wait(pid);
        if status != E_AGAIN {
            return status;
        }
        if !closing && held(display, home) >= ui::HOLD_CLOSE {
            println!("launcher: {} is not responding, closing it", app.name);
            closing = kill(pid) == 0;
        }
        sleep(5);
    }
}

impl Screen for Home {
    fn title(&self) -> &'static [u8] {
        b"NEBULA"
    }

    fn draw(&mut self, ui: &mut Ui) {
        for (i, app) in APPS.iter().enumerate() {
            let r = icon(ui, i);
            ui.button(r, app.colour, &app.name.as_bytes()[..1], 7);
            let under = Rect {
                y: r.y + r.h + 4,
                h: 24,
                ..r
            };
            ui.canvas.label(under, 2, ui::WHITE, app.name.as_bytes());
        }
        if let Some((name, why)) = self.notice {
            let text = Text::of(format_args!("{name} {why}"));
            // In the gap above the first row of icons, so it covers none of them.
            let bar = Rect {
                y: TOP + 2,
                h: (icon(ui, 0).y - TOP - 4).clamp(18, 40),
                ..ui.body()
            };
            ui.button(bar, 0x0080_2030, text.get(), 2);
        }
    }

    fn button_at(&self, ui: &Ui, x: usize, y: usize) -> Option<Rect> {
        (0..APPS.len())
            .map(|i| icon(ui, i))
            .find(|r| r.contains(x, y))
    }

    fn press(&mut self, ui: &mut Ui, button: Rect) {
        if let Some(app) = APPS.iter().enumerate().find(|a| icon(ui, a.0) == button) {
            let app = app.1;
            let outcome = start(self.held, app, ui.home_button());
            self.notice = outcome.err().map(|why| (app.name, why));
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
    println!("launcher: ready");
    let mut home = Home {
        held: Held { fs, display },
        notice: None,
    };
    ui::run(&mut screen, &mut home, true);
    0
}

entry!(main);

#[cfg(not(target_os = "none"))]
fn main() {}
