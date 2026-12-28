//! System information, and buttons that crash or freeze this app on purpose to show that
//! the rest of the system carries on.
#![cfg_attr(target_os = "none", no_std, no_main)]
use libos::gfx::Rect;
use libos::ui::{self, Screen, Text, Ui};
use libos::*;

struct About;

fn crash_button(ui: &Ui) -> Rect {
    let body = ui.body();
    Rect {
        x: 20,
        y: body.y + body.h - 70,
        w: ui.width - 40,
        h: 52,
    }
}

fn freeze_button(ui: &Ui) -> Rect {
    let crash = crash_button(ui);
    Rect {
        y: crash.y - crash.h - 12,
        ..crash
    }
}

impl Screen for About {
    fn title(&self) -> &'static [u8] {
        b"ABOUT"
    }

    fn draw(&mut self, ui: &mut Ui) {
        let arch = if cfg!(target_arch = "aarch64") {
            "AARCH64"
        } else {
            "ARMV7"
        };
        ui.line(0, ui::ACCENT, b"NEBULA OS");
        let rows = [
            Text::of(format_args!("PROCESSOR: {arch}")),
            Text::of(format_args!("CORES: {}", info(INFO_NCPU))),
            Text::of(format_args!("MEMORY: {} MB", info(INFO_RAM_MIB))),
            Text::of(format_args!("FREE: {} MB", info(INFO_FREE_PAGES) / 256)),
            Text::of(format_args!("SCREEN: {}X{}", ui.width, ui.height)),
        ];
        for (i, t) in rows.iter().enumerate() {
            ui.line(i + 2, ui::WHITE, t.get());
        }
        ui.line(8, ui::GREY, b"HOLD HOME TO CLOSE A");
        ui.line(9, ui::GREY, b"FROZEN APP.");
        ui.button(freeze_button(ui), 0x0080_5010, b"TEST: FREEZE THIS APP", 2);
        ui.button(crash_button(ui), 0x0080_2030, b"TEST: CRASH THIS APP", 2);
    }

    fn button_at(&self, ui: &Ui, x: usize, y: usize) -> Option<Rect> {
        [freeze_button(ui), crash_button(ui)]
            .into_iter()
            .find(|r| r.contains(x, y))
    }

    fn press(&mut self, ui: &mut Ui, button: Rect) {
        if button == freeze_button(ui) {
            println!("about: freezing on purpose");
            loop {
                core::hint::spin_loop();
            }
        }
        println!("about: reading kernel memory on purpose");
        // SAFETY: deliberately not safe. The address is the kernel's, so the hardware
        // stops this process here and nothing after the read is relied upon.
        unsafe { core::ptr::read_volatile(0x4008_0000 as *const u32) };
        println!("about: FAIL the kernel let us read its memory");
    }
}

fn main(count: usize) -> usize {
    let Some([display]) = grants(count) else {
        return 2;
    };
    let Some(mut screen) = Ui::open(display) else {
        return 3;
    };
    // Exact, for the long-running test to compare.
    println!("about: {} free pages", info(INFO_FREE_PAGES));
    ui::run(&mut screen, &mut About, false);
    0
}

entry!(main);

#[cfg(not(target_os = "none"))]
fn main() {}
