//! One wrapper per system call (`svc #0`), and starting programs with permissions.
use crate::abi::*;
use crate::{gfx, touch};

/// Raw system call.
#[cfg_attr(not(target_os = "none"), allow(unused_unsafe))]
pub fn call(n: usize, a: [usize; 5]) -> isize {
    let r: isize;
    // SAFETY: the kernel validates every argument; only r0/x0 is modified.
    unsafe {
        #[cfg(all(target_arch = "aarch64", target_os = "none"))]
        core::arch::asm!("svc #0", in("x8") n, inlateout("x0") a[0] => r, in("x1") a[1],
                         in("x2") a[2], in("x3") a[3], in("x4") a[4], options(nostack));
        #[cfg(all(target_arch = "arm", target_os = "none"))]
        core::arch::asm!("svc #0", in("r7") n, inlateout("r0") a[0] => r, in("r1") a[1],
                         in("r2") a[2], in("r3") a[3], in("r4") a[4], options(nostack));
        // Host builds (tests) have no kernel to call.
        #[cfg(not(target_os = "none"))]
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

// ---- permissions ---------------------------------------------------------------------
/// Start a program and hand it `grants` (handle, rights) in order. Returns its pid.
pub fn launch(fs: usize, path: &str, grants: &[(usize, u32)]) -> isize {
    let inbox = endpoint();
    if inbox < 0 {
        return inbox;
    }
    let inbox = inbox as usize;
    let message = [0; MSG_BYTES];
    // Queued before the program starts, so it never waits for the launcher.
    let mut result = 0;
    for &(handle, rights) in grants {
        if result == 0 {
            result = send(inbox, &message, handle, rights);
        }
    }
    if result == 0 {
        result = spawn(fs, path, inbox, RIGHT_READ, grants.len());
    }
    close(inbox);
    result
}

/// The app's side of `launch`: the handles it was given, in the order they were sent.
pub fn grants<const N: usize>(count: usize) -> Option<[usize; N]> {
    if count != N {
        return None;
    }
    let mut out = [0; N];
    let mut message = [0; MSG_BYTES];
    for slot in &mut out {
        let h = recv(BOOT_HANDLE, &mut message);
        if h < 0 || h as usize == NO_HANDLE {
            return None;
        }
        *slot = h as usize;
    }
    close(BOOT_HANDLE);
    Some(out)
}
