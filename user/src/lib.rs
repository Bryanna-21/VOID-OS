//! Runtime for Nebula Mobile user programs: system call wrappers and printing.
#![no_std]

#[path = "../../src/abi.rs"]
pub mod abi;
pub use abi::*;

#[path = "../../src/calc.rs"]
pub mod calc;
#[path = "../../src/edit.rs"]
pub mod edit;
#[path = "../../src/gfx.rs"]
pub mod gfx;
#[path = "../../src/touch.rs"]
pub mod touch;
pub mod ui;

use core::fmt::{self, Write};

/// Raw system call.
pub fn call(n: usize, a: [usize; 5]) -> isize {
    let r: isize;
    // SAFETY: the kernel validates every argument; only r0/x0 is modified.
    unsafe {
        #[cfg(target_arch = "aarch64")]
        core::arch::asm!("svc #0", in("x8") n, inlateout("x0") a[0] => r, in("x1") a[1],
                         in("x2") a[2], in("x3") a[3], in("x4") a[4], options(nostack));
        #[cfg(target_arch = "arm")]
        core::arch::asm!("svc #0", in("r7") n, inlateout("r0") a[0] => r, in("r1") a[1],
                         in("r2") a[2], in("r3") a[3], in("r4") a[4], options(nostack));
        #[cfg(not(any(target_arch = "aarch64", target_arch = "arm")))]
        {
            let _ = (n, a);
            r = E_INVAL;
        }
    }
    r
}

pub fn exit(code: usize) -> ! {
    loop {
        call(SYS_EXIT, [code, 0, 0, 0, 0]);
    }
}
pub fn yield_now() {
    call(SYS_YIELD, [0; 5]);
}
pub fn sleep(ticks: usize) {
    call(SYS_SLEEP, [ticks, 0, 0, 0, 0]);
}
pub fn ticks() -> usize {
    call(SYS_TICKS, [0; 5]) as usize
}
pub fn info(what: usize) -> usize {
    call(SYS_INFO, [what, 0, 0, 0, 0]) as usize
}
pub fn write(s: &[u8]) -> isize {
    call(SYS_WRITE, [s.as_ptr() as usize, s.len(), 0, 0, 0])
}
pub fn screen_size(display: usize) -> Option<(usize, usize)> {
    let v = call(SYS_SCREEN, [display, 0, 0, 0, 0]);
    (v > 0).then_some((v as usize >> 16, v as usize & 0xffff))
}
pub fn blit(display: usize, pixels: *const u32, r: gfx::Rect) -> isize {
    call(
        SYS_BLIT,
        [
            display,
            pixels as usize,
            r.x << 16 | r.y,
            r.w << 16 | r.h,
            0,
        ],
    )
}
pub fn next_touch(display: usize) -> Option<touch::Touch> {
    let v = call(SYS_TOUCH, [display, 0, 0, 0, 0]);
    usize::try_from(v).ok().and_then(touch::Touch::unpack)
}
pub fn console_read(b: &mut [u8]) -> isize {
    call(
        SYS_CONSOLE_READ,
        [b.as_mut_ptr() as usize, b.len(), 0, 0, 0],
    )
}
pub fn map(pages: usize) -> Result<*mut u8, isize> {
    match call(SYS_MAP, [pages, 0, 0, 0, 0]) {
        // User addresses may be above isize::MAX on 32-bit; errors are small negatives.
        e @ -16..=-1 => Err(e),
        a => Ok(a as usize as *mut u8),
    }
}
/// Start `name` with handle `give` (rights limited to `mask`) as its handle 0.
pub fn spawn(fs: usize, name: &str, give: usize, mask: u32, arg: usize) -> isize {
    call(
        SYS_SPAWN,
        [
            fs,
            name.as_ptr() as usize,
            name.len(),
            give | (mask as usize) << 16,
            arg,
        ],
    )
}
pub fn wait(pid: usize) -> isize {
    call(SYS_WAIT, [pid, 0, 0, 0, 0])
}
pub fn endpoint() -> isize {
    call(SYS_EP_CREATE, [0; 5])
}
pub fn send(h: usize, msg: &[u8; MSG_BYTES], give: usize, mask: u32) -> isize {
    call(SYS_SEND, [h, msg.as_ptr() as usize, give, mask as usize, 0])
}
/// Returns the handle that came with the message, or `NO_HANDLE`.
pub fn recv(h: usize, msg: &mut [u8; MSG_BYTES]) -> isize {
    call(SYS_RECV, [h, msg.as_mut_ptr() as usize, 0, 0, 0])
}
pub fn close(h: usize) -> isize {
    call(SYS_CLOSE, [h, 0, 0, 0, 0])
}
pub fn open(fs: usize, name: &str, flags: usize) -> isize {
    call(SYS_OPEN, [fs, name.as_ptr() as usize, name.len(), flags, 0])
}
pub fn read(h: usize, b: &mut [u8]) -> isize {
    call(SYS_READ, [h, b.as_mut_ptr() as usize, b.len(), 0, 0])
}
pub fn fwrite(h: usize, b: &[u8]) -> isize {
    call(SYS_FWRITE, [h, b.as_ptr() as usize, b.len(), 0, 0])
}
pub fn seek(h: usize, off: usize) -> isize {
    call(SYS_SEEK, [h, off, 0, 0, 0])
}
pub fn remove(fs: usize, name: &str) -> isize {
    call(SYS_REMOVE, [fs, name.as_ptr() as usize, name.len(), 0, 0])
}
pub fn list(fs: usize, index: usize, name: &mut [u8; NAME_MAX]) -> isize {
    call(SYS_LIST, [fs, index, name.as_mut_ptr() as usize, 0, 0])
}

struct Line {
    buf: [u8; 160],
    len: usize,
}
impl Write for Line {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        for &b in s.as_bytes() {
            if self.len < self.buf.len() {
                self.buf[self.len] = b;
                self.len += 1;
            }
        }
        Ok(())
    }
}
/// Print one line with a single system call, so lines from different CPUs do not mix.
pub fn print(args: fmt::Arguments) {
    let mut l = Line {
        buf: [0; 160],
        len: 0,
    };
    let _ = l.write_fmt(args);
    let _ = l.write_str("\n");
    write(&l.buf[..l.len]);
}
#[macro_export]
macro_rules! println {
    ($($a:tt)*) => { $crate::print(core::format_args!($($a)*)) };
}

/// Defines the program entry point.
#[macro_export]
macro_rules! entry {
    ($main:path) => {
        #[unsafe(no_mangle)]
        #[unsafe(link_section = ".text._start")]
        pub extern "C" fn _start(arg: usize) -> ! {
            $crate::exit($main(arg))
        }
    };
}

#[cfg(target_os = "none")]
#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    write(b"user program panicked\n");
    exit(101)
}
