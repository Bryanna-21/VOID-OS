//! Text output. Everything goes to the PL011 serial port. Kernel messages are also shown
//! on the screen, during boot until programs take it over and again after a fatal error.
use crate::drivers::display;
use crate::sched::sync::SpinLock;
use core::fmt::{self, Write};
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering::*};
use nebula_core::gfx::{CELL, Canvas};
use nebula_core::textlog::TextLog;

/// Replaced by the address in the device tree as soon as it has been parsed.
static UART: AtomicUsize = AtomicUsize::new(0x0900_0000);
/// Set while kernel messages are drawn on the screen.
static ON_SCREEN: AtomicBool = AtomicBool::new(false);
static LOG: SpinLock<TextLog> = SpinLock::new(TextLog::new());

const BOOT_BACKGROUND: u32 = 0x0005_0810;
const FATAL_BACKGROUND: u32 = 0x0050_1018;
const TEXT: u32 = 0x00f0_f4ff;
const LINE_HEIGHT: usize = 10;

fn mmio_r(a: usize) -> u32 {
    // SAFETY: callers pass registers inside the Device-mapped MMIO window.
    unsafe { core::ptr::read_volatile(a as *const u32) }
}
fn mmio_w(a: usize, v: u32) {
    // SAFETY: callers pass registers inside the Device-mapped MMIO window.
    unsafe { core::ptr::write_volatile(a as *mut u32, v) }
}

pub fn uart_init(base: u64) {
    let u = base as usize;
    UART.store(u, Relaxed);
    mmio_w(u + 0x30, 0);
    mmio_w(u + 0x44, 0x7ff);
    mmio_w(u + 0x24, 13);
    mmio_w(u + 0x28, 1);
    mmio_w(u + 0x2c, 0x70);
    mmio_w(u + 0x30, 0x301);
}

fn uart_put(b: u8) {
    let u = UART.load(Relaxed);
    for _ in 0..200_000 {
        if mmio_r(u + 0x18) & (1 << 5) == 0 {
            mmio_w(u, b as u32);
            return;
        }
    }
}

pub fn uart_get() -> Option<u8> {
    let u = UART.load(Relaxed);
    (mmio_r(u + 0x18) & (1 << 4) == 0).then(|| mmio_r(u) as u8)
}

fn uart_text(bytes: &[u8]) {
    for &b in bytes {
        if b == b'\n' {
            uart_put(b'\r');
        }
        uart_put(b);
    }
}

fn draw(log: &TextLog, background: u32) {
    let Some((pixels, width, height)) = display::surface() else {
        return;
    };
    let Some(mut canvas) = Canvas::new(pixels, width, height) else {
        return;
    };
    canvas.rect(0, 0, width, height, background);
    let rows = (height - 8) / LINE_HEIGHT;
    log.rows((width - 8) / CELL, rows, |row, text| {
        canvas.text(4, 4 + row * LINE_HEIGHT, 1, TEXT, text);
    });
    display::flush_all();
}

struct Kernel<'a>(&'a mut TextLog);
impl Write for Kernel<'_> {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        uart_text(s.as_bytes());
        self.0.push(s.as_bytes());
        Ok(())
    }
}

/// Kernel messages (`kprintln!`).
pub fn print(args: fmt::Arguments) {
    LOG.with(|log| {
        let _ = Kernel(log).write_fmt(args);
        if ON_SCREEN.load(SeqCst) {
            draw(log, BOOT_BACKGROUND);
        }
    });
}

/// Output of a user program: serial only, and without control sequences.
pub fn write_user(bytes: &[u8]) {
    LOG.with(|_| {
        for &b in bytes {
            let ok = matches!(b, b'\n' | 8 | 0x20..0x7f);
            uart_text(&[if ok { b } else { b'?' }]);
        }
    });
}

/// Show the boot messages so far, and new ones as they come. Call once there is a screen,
/// while only the boot CPU is running.
pub fn attach_screen() {
    ON_SCREEN.store(true, SeqCst);
    LOG.with(|log| draw(log, BOOT_BACKGROUND));
}

/// From now on the screen belongs to programs.
pub fn release_screen() {
    ON_SCREEN.store(false, SeqCst);
}

/// Take the screen back to show what went wrong. Returns false if there is no screen.
pub fn fatal_screen() -> bool {
    ON_SCREEN.store(false, SeqCst);
    LOG.with(|log| draw(log, FATAL_BACKGROUND));
    display::surface().is_some()
}
