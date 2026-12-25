//! The launcher: shows the apps, starts one as its own process with only the permissions
//! it needs, and comes back when it ends.
#![cfg_attr(target_os = "none", no_std, no_main)]
use libos::gfx::Rect;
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
    /// Listing and reading files.
    ReadFiles,
    /// One file, read and write; nothing else on the disk.
    OneFile(&'static str),
}

struct App {
    name: &'static str,
    path: &'static str,
    colour: u32,
    needs: Needs,
}

const APPS: [App; 5] = [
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
        needs: Needs::ReadFiles,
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
        needs: Needs::OneFile("home/note"),
    },
];

struct Home {
    held: Held,
    /// Why the last app ended, if it did not end properly.
    notice: Option<(&'static str, &'static str)>,
}

fn icon(ui: &Ui, i: usize) -> Rect {
    let body = ui.body().h;
    let side = (ui.width * 3 / 10).min(body / 4);
    let gap = (ui.width - 2 * side) / 3;
    let down = gap.min((body - 3 * side) / 4);
    Rect {
        x: gap + (i % 2) * (side + gap),
        y: TOP + down + (i / 2) * (side + down),
        w: side,
        h: side,
    }
}

/// Start the app and wait until it ends.
fn start(held: Held, app: &App) -> Result<(), &'static str> {
    let Held { fs, display } = held;
    let all = RIGHT_READ | RIGHT_WRITE;
    let screen = (display, all);
    let pid = match app.needs {
        Needs::Nothing => launch(fs, app.path, &[screen]),
        Needs::ReadFiles => launch(fs, app.path, &[screen, (fs, RIGHT_READ)]),
        Needs::OneFile(name) => {
            let file = open(fs, name, OPEN_CREATE | OPEN_WRITE);
            if file < 0 {
                return Err("COULD NOT OPEN ITS FILE");
            }
            let pid = launch(fs, app.path, &[screen, (file as usize, all)]);
            close(file as usize);
            pid
        }
    };
    if pid < 0 {
        return Err("COULD NOT START");
    }
    println!("launcher: started {} pid {pid}", app.name);
    let status = wait(pid as usize);
    println!("launcher: {} ended with {status}", app.name);
    if status == 0 {
        Ok(())
    } else {
        Err("STOPPED UNEXPECTEDLY")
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
            self.notice = start(self.held, app).err().map(|why| (app.name, why));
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
