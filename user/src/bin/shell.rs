//! The home screen: a status bar, four small apps and a HOME button.
#![cfg_attr(target_os = "none", no_std, no_main)]
use nebula_user::calc::Calc;
use nebula_user::gfx::{CELL, Canvas, Rect};
use nebula_user::touch::{Phase, Touch};
use nebula_user::*;

const SCREEN: usize = DISPLAY_HANDLE;
const BACKGROUND: u32 = 0x0010_1626;
const BAR: u32 = 0x0005_0810;
const PANEL: u32 = 0x0022_2c45;
const PRESSED: u32 = 0x004a_5a8a;
const WHITE: u32 = 0x00f0_f4ff;
const GREY: u32 = 0x008a_94ad;
const ACCENT: u32 = 0x007c_5cff;
const ICONS: [u32; 4] = [0x002f_80ed, 0x0027_ae60, 0x00f2_994a, 0x00eb_5757];

#[derive(Clone, Copy, PartialEq, Eq)]
enum App {
    Home,
    About,
    Files,
    Calc,
    Paint,
}
const APPS: [(App, &str); 4] = [
    (App::About, "ABOUT"),
    (App::Files, "FILES"),
    (App::Calc, "CALC"),
    (App::Paint, "PAINT"),
];
const KEYS: &[u8; 16] = b"789/456*123-C0=+";

struct Layout {
    width: usize,
    height: usize,
}
impl Layout {
    const TOP: usize = 44;
    const BOTTOM: usize = 72;
    fn status(&self) -> Rect {
        Rect {
            x: 0,
            y: 0,
            w: self.width,
            h: Self::TOP,
        }
    }
    fn body(&self) -> Rect {
        let h = self.height - Self::TOP - Self::BOTTOM;
        Rect {
            x: 0,
            y: Self::TOP,
            w: self.width,
            h,
        }
    }
    fn home_button(&self) -> Rect {
        let w = self.width / 2;
        Rect {
            x: self.width / 4,
            y: self.height - Self::BOTTOM + 12,
            w,
            h: Self::BOTTOM - 24,
        }
    }
    fn icon(&self, i: usize) -> Rect {
        // The height limit matters on a wide screen.
        let side = (self.width * 3 / 10).min(self.body().h / 3);
        let gap = (self.width - 2 * side) / 3;
        let down = gap.min((self.body().h - 2 * side) / 3);
        Rect {
            x: gap + (i % 2) * (side + gap),
            y: Self::TOP + down + (i / 2) * (side + down),
            w: side,
            h: side,
        }
    }
    fn key(&self, i: usize) -> Rect {
        let gap = 8;
        let w = (self.width - 5 * gap) / 4;
        let h = (self.body().h - 130 - 5 * gap) / 4;
        Rect {
            x: gap + (i % 4) * (w + gap),
            y: Self::TOP + 130 + (i / 4) * (h + gap),
            w,
            h,
        }
    }
    fn clear_button(&self) -> Rect {
        Rect {
            x: self.width - 110,
            y: Self::TOP + 10,
            w: 100,
            h: 44,
        }
    }
}

/// A short line of text assembled without allocation.
struct Text {
    buf: [u8; 48],
    len: usize,
}
impl Text {
    fn of(args: core::fmt::Arguments) -> Text {
        let mut t = Text {
            buf: [0; 48],
            len: 0,
        };
        let _ = core::fmt::Write::write_fmt(&mut t, args);
        t
    }
    fn get(&self) -> &[u8] {
        &self.buf[..self.len]
    }
}
impl core::fmt::Write for Text {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        for &b in s.as_bytes().iter().take(self.buf.len() - self.len) {
            self.buf[self.len] = b;
            self.len += 1;
        }
        Ok(())
    }
}

struct Shell<'a> {
    canvas: Canvas<'a>,
    at: Layout,
    app: App,
    calc: Calc,
    /// The button the finger went down on.
    held: Option<Rect>,
    /// Where the finger last was while painting.
    last: Option<(usize, usize)>,
}

impl Shell<'_> {
    fn show(&self, r: Rect) {
        blit(SCREEN, self.canvas.pixels().as_ptr(), r);
    }

    fn button(&mut self, r: Rect, fill: u32, label: &[u8], scale: usize) {
        let fill = if self.held == Some(r) { PRESSED } else { fill };
        self.canvas.rect(r.x, r.y, r.w, r.h, fill);
        self.canvas.label(r, scale, WHITE, label);
    }

    fn status(&mut self) {
        let r = self.at.status();
        self.canvas.rect(r.x, r.y, r.w, r.h, BAR);
        self.canvas.text(12, 15, 2, WHITE, b"NEBULA");
        let s = ticks() / 100;
        let up = Text::of(format_args!("UP {:02}:{:02}", s / 60, s % 60));
        let x = r.w.saturating_sub(12 + up.len * CELL * 2);
        self.canvas.text(x, 15, 2, GREY, up.get());
    }

    /// Redraw everything.
    fn draw(&mut self) {
        let (w, h) = (self.at.width, self.at.height);
        self.canvas.rect(0, 0, w, h, BACKGROUND);
        self.status();
        self.canvas
            .rect(0, h - Layout::BOTTOM, w, Layout::BOTTOM, BAR);
        self.button(self.at.home_button(), PANEL, b"HOME", 2);
        match self.app {
            App::Home => {
                for (i, (_, name)) in APPS.iter().enumerate() {
                    let r = self.at.icon(i);
                    self.button(r, ICONS[i], &name.as_bytes()[..1], 8);
                    let under = Rect {
                        x: r.x,
                        y: r.y + r.h + 4,
                        w: r.w,
                        h: 24,
                    };
                    self.canvas.label(under, 2, WHITE, name.as_bytes());
                }
            }
            App::About => self.about(),
            App::Files => self.files(),
            App::Calc => {
                self.display();
                for (i, k) in KEYS.iter().enumerate() {
                    let fill = if k.is_ascii_digit() { PANEL } else { ACCENT };
                    self.button(self.at.key(i), fill, core::slice::from_ref(k), 4);
                }
            }
            App::Paint => {
                self.canvas
                    .text(12, Layout::TOP + 25, 2, GREY, b"DRAW WITH A FINGER");
                self.button(self.at.clear_button(), PANEL, b"CLEAR", 2);
            }
        }
        self.show(Rect { x: 0, y: 0, w, h });
    }

    fn line(&mut self, row: usize, colour: u32, text: &[u8]) {
        self.canvas
            .text(20, Layout::TOP + 24 + row * 30, 2, colour, text);
    }

    fn about(&mut self) {
        let arch = if cfg!(target_arch = "aarch64") {
            "AARCH64"
        } else {
            "ARMV7"
        };
        let free = info(INFO_FREE_PAGES) / 256;
        self.line(0, ACCENT, b"NEBULA OS");
        let rows = [
            Text::of(format_args!("PROCESSOR: {arch}")),
            Text::of(format_args!("CORES: {}", info(INFO_NCPU))),
            Text::of(format_args!("MEMORY: {} MB", info(INFO_RAM_MIB))),
            Text::of(format_args!("FREE: {free} MB")),
            Text::of(format_args!("SCREEN: {}X{}", self.at.width, self.at.height)),
        ];
        for (i, t) in rows.iter().enumerate() {
            self.line(i + 2, WHITE, t.get());
        }
    }

    fn files(&mut self) {
        self.line(0, ACCENT, b"FILES");
        let mut name = [0u8; NAME_MAX];
        let rows = (self.at.body().h - 90) / 30;
        for i in 0..rows {
            let n = list(BOOT_HANDLE, i, &mut name);
            if n < 0 {
                break;
            }
            let shown = (n as usize).min((self.at.width - 40) / (CELL * 2));
            self.line(i + 2, WHITE, &name[..shown]);
        }
    }

    /// The calculator's number line.
    fn display(&mut self) {
        let r = Rect {
            x: 8,
            y: Layout::TOP + 12,
            w: self.at.width - 16,
            h: 106,
        };
        self.canvas.rect(r.x, r.y, r.w, r.h, BAR);
        let mut buf = [0; 16];
        let text = self.calc.show(&mut buf);
        let x = (r.x + r.w).saturating_sub(16 + text.len() * CELL * 5);
        self.canvas.text(x, r.y + 36, 5, WHITE, text);
    }

    fn open(&mut self, app: App) {
        self.app = app;
        let name = APPS.iter().find(|a| a.0 == app).map_or("HOME", |a| a.1);
        println!("shell: screen {name}");
    }

    /// The button under a point, if any.
    fn hit(&self, x: usize, y: usize) -> Option<Rect> {
        let inside = |r: &Rect| r.contains(x, y);
        let home = Some(self.at.home_button()).filter(inside);
        home.or_else(|| match self.app {
            App::Home => (0..4).map(|i| self.at.icon(i)).find(inside),
            App::Calc => (0..16).map(|i| self.at.key(i)).find(inside),
            App::Paint => Some(self.at.clear_button()).filter(inside),
            App::About | App::Files => None,
        })
    }

    fn press(&mut self, r: Rect) {
        if r == self.at.home_button() {
            self.open(App::Home);
        } else if self.app == App::Home {
            if let Some(i) = (0..4).find(|&i| self.at.icon(i) == r) {
                self.open(APPS[i].0);
            }
        } else if self.app == App::Calc
            && let Some(i) = (0..16).find(|&i| self.at.key(i) == r)
        {
            self.calc.key(KEYS[i]);
            let mut buf = [0; 16];
            let shown = self.calc.show(&mut buf);
            println!("shell: calc {}", core::str::from_utf8(shown).unwrap_or("?"));
        }
        // CLEAR needs nothing more: the redraw empties the page.
    }

    /// Join the finger's last position to this one.
    fn paint(&mut self, x: usize, y: usize) {
        let body = self.at.body();
        let area = Rect {
            y: body.y + 64,
            h: body.h - 64,
            ..body
        };
        let from = self.last.unwrap_or((x, y));
        if let Some(changed) = self.canvas.stroke(from, (x, y), 9, area, ACCENT) {
            self.show(changed);
        }
        self.last = Some((x, y));
    }

    /// A button acts when the finger lifts on the button it went down on.
    fn touch(&mut self, t: Touch) {
        let (x, y) = (t.x as usize, t.y as usize);
        match t.phase {
            Phase::Down => {
                self.last = None;
                self.held = self.hit(x, y);
                if let Some(r) = self.held {
                    let under = Rect {
                        x: r.x,
                        y: r.y,
                        w: r.w,
                        h: 4,
                    };
                    self.canvas.rect(under.x, under.y, under.w, under.h, WHITE);
                    self.show(under);
                } else if self.app == App::Paint {
                    self.paint(x, y);
                }
            }
            Phase::Move => {
                if self.app == App::Paint && self.held.is_none() {
                    self.paint(x, y);
                }
            }
            Phase::Up => {
                if self.app == App::Paint && self.held.is_none() {
                    self.paint(x, y);
                }
                self.last = None;
                if let Some(r) = self.held.take() {
                    if r.contains(x, y) {
                        self.press(r);
                    }
                    self.draw();
                }
            }
        }
    }
}

/// The kernel must refuse rectangles off the screen and buffers we do not own.
fn refuses_bad_blits(width: usize, height: usize, pixels: *const u32) -> bool {
    let off = Rect {
        x: width - 1,
        y: 0,
        w: 2,
        h: 1,
    };
    let tall = Rect {
        x: 0,
        y: 0,
        w: 1,
        h: height + 1,
    };
    let one = Rect {
        x: 0,
        y: 0,
        w: 1,
        h: 1,
    };
    blit(SCREEN, pixels, off) == E_INVAL
        && blit(SCREEN, pixels, tall) == E_INVAL
        && blit(SCREEN, core::ptr::null(), one) == E_FAULT
        && blit(SCREEN, 0x4008_0000 as *const u32, one) == E_FAULT
}

fn main(_: usize) -> usize {
    let Some((width, height)) = screen_size(SCREEN) else {
        println!("shell: no screen");
        return 1;
    };
    if width < 320 || height < 480 {
        println!("shell: screen {width}x{height} is too small");
        return 1;
    }
    let Ok(memory) = map((width * height * 4).div_ceil(4096)) else {
        println!("shell: no memory for the screen");
        return 1;
    };
    // SAFETY: freshly mapped, page aligned, large enough, and used only through `Canvas`.
    let buffer = unsafe { core::slice::from_raw_parts_mut(memory as *mut u32, width * height) };
    let Some(canvas) = Canvas::new(buffer, width, height) else {
        return 1;
    };
    if !refuses_bad_blits(width, height, canvas.pixels().as_ptr()) {
        println!("shell: FAIL the kernel accepted a bad blit");
        return 1;
    }
    let mut shell = Shell {
        canvas,
        at: Layout { width, height },
        app: App::Home,
        calc: Calc::default(),
        held: None,
        last: None,
    };
    shell.draw();
    println!("shell: ready");
    let mut second = ticks() / 100;
    loop {
        while let Some(t) = next_touch(SCREEN) {
            shell.touch(t);
        }
        if ticks() / 100 != second {
            second = ticks() / 100;
            shell.status();
            shell.show(shell.at.status());
        }
        sleep(2);
    }
}

entry!(main);

#[cfg(not(target_os = "none"))]
fn main() {}
