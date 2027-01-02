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
/// The time now and how to show it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Time {
    /// Seconds since 1970 in UTC, or 0 if the machine has no clock.
    pub utc: u32,
    pub zone: i32,
    /// 12 or 24.
    pub hours: u32,
}

impl Time {
    /// Seconds since 1970 as a clock in the chosen zone shows them.
    pub fn local(&self) -> u64 {
        u64::from(self.utc).saturating_add_signed(i64::from(self.zone) * 60)
    }
}

pub fn time() -> Time {
    let mut words = [0u32; 3];
    if call(SYS_TIME, [words.as_mut_ptr() as usize, 0, 0, 0, 0]) != 0 {
        return Time::default();
    }
    Time {
        utc: words[0],
        zone: words[1] as i32,
        hours: words[2],
    }
}

pub fn set_clock(display: usize, zone: i32, hours: u32, shift: i32) -> isize {
    call(
        SYS_SET_CLOCK,
        [display, zone as usize, hours as usize, shift as usize, 0],
    )
}

/// One running process.
#[derive(Clone, Copy, Default)]
pub struct Process {
    pub pid: u32,
    pub parent: u32,
    pub pages: u32,
    pub ticks: u32,
    /// `PROCESS_*`.
    pub state: u32,
    name: [u8; PROCESS_NAME],
}

impl Process {
    pub fn name(&self) -> &str {
        let len = self
            .name
            .iter()
            .position(|&b| b == 0)
            .unwrap_or(PROCESS_NAME);
        core::str::from_utf8(&self.name[..len]).unwrap_or("?")
    }

    pub fn state_name(&self) -> &'static str {
        match self.state {
            PROCESS_RUNNING => "running",
            PROCESS_READY => "ready",
            _ => "waiting",
        }
    }
}

/// The `index`-th running process. `handle` must carry `RIGHT_SYSTEM`.
pub fn process(handle: usize, index: usize) -> Result<Process, isize> {
    let mut raw = [0u8; PROCESS_BYTES];
    let r = call(
        SYS_PROCESS,
        [handle, index, raw.as_mut_ptr() as usize, 0, 0],
    );
    if r < 0 {
        return Err(r);
    }
    let word = |i: usize| u32::from_le_bytes(core::array::from_fn(|b| raw[i * 4 + b]));
    let mut name = [0; PROCESS_NAME];
    name.copy_from_slice(&raw[20..]);
    Ok(Process {
        pid: word(0),
        parent: word(1),
        pages: word(2),
        ticks: word(3),
        state: word(4),
        name,
    })
}

/// Install or update the package in the file `path`. `handle` must carry `RIGHT_SYSTEM`.
pub fn install(handle: usize, path: &str) -> isize {
    call(
        SYS_INSTALL,
        [handle, path.as_ptr() as usize, path.len(), 0, 0],
    )
}

/// Remove an installed package and its data. `handle` must carry `RIGHT_SYSTEM`.
pub fn uninstall(handle: usize, name: &str) -> isize {
    call(
        SYS_UNINSTALL,
        [handle, name.as_ptr() as usize, name.len(), 0, 0],
    )
}

/// Turn off or restart (`POWER_*`). Returns only if that was refused.
pub fn power(handle: usize, what: usize) -> isize {
    call(SYS_POWER, [handle, what, 0, 0, 0])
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
/// Like `wait`, but answers `E_AGAIN` while the child is still running.
pub fn try_wait(pid: usize) -> isize {
    call(SYS_WAIT, [pid, WAIT_NOW, 0, 0, 0])
}
pub fn kill(pid: usize) -> isize {
    call(SYS_KILL, [pid, 0, 0, 0, 0])
}
/// Ticks for which a finger has been held inside `r`; see `SYS_HELD`.
pub fn held(display: usize, r: gfx::Rect) -> usize {
    let v = call(SYS_HELD, [display, r.x << 16 | r.y, r.w << 16 | r.h, 0, 0]);
    usize::try_from(v).unwrap_or(0)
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
pub fn mkdir(fs: usize, name: &str) -> isize {
    call(SYS_MKDIR, [fs, name.as_ptr() as usize, name.len(), 0, 0])
}
pub fn rename(fs: usize, from: &str, to: &str) -> isize {
    call(
        SYS_RENAME,
        [
            fs,
            from.as_ptr() as usize,
            from.len(),
            to.as_ptr() as usize,
            to.len(),
        ],
    )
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

/// Verify an installed package, or keep an app off the network or let it back.
pub fn guard(handle: usize, what: usize, name: &str) -> isize {
    call(
        SYS_GUARD,
        [handle, what, name.as_ptr() as usize, name.len(), 0],
    )
}

// ---- the screen lock -----------------------------------------------------------------
fn lock_call(handle: usize, what: usize, text: &[u8]) -> isize {
    call(
        SYS_LOCK,
        [handle, what, text.as_ptr() as usize, text.len(), 0],
    )
}
/// 1 if a PIN is set, 0 if not. `handle` must carry `RIGHT_LOCK`, as for all of these.
pub fn pin_status(handle: usize) -> isize {
    lock_call(handle, LOCK_STATUS, &[])
}
/// 0 if this is the PIN, `E_PERM` if not, `E_AGAIN` if it is too soon to try.
pub fn pin_check(handle: usize, pin: &[u8]) -> isize {
    lock_call(handle, LOCK_CHECK, pin)
}
/// Seconds to wait before a PIN is looked at.
pub fn pin_wait(handle: usize) -> isize {
    lock_call(handle, LOCK_WAIT, &[])
}
/// Set, change or (with an empty `new`) remove the PIN.
pub fn pin_set(handle: usize, old: &[u8], new: &[u8]) -> isize {
    let mut text = [0u8; 2 * PIN_MAX + 1];
    if old.len() > PIN_MAX || new.len() > PIN_MAX {
        return E_INVAL;
    }
    let len = old.len() + 1 + new.len();
    text[..old.len()].copy_from_slice(old);
    text[old.len()] = b'\n';
    text[old.len() + 1..len].copy_from_slice(new);
    lock_call(handle, LOCK_SET, &text[..len])
}
/// Forget the PIN without knowing it. `fs` must be the filesystem.
pub fn pin_reset(fs: usize) -> isize {
    lock_call(fs, LOCK_RESET, &[])
}

// ---- the modem -----------------------------------------------------------------------
/// 1 if there is a modem. `handle` must carry `RIGHT_PHONE`, as for all of these.
pub fn modem_present(handle: usize) -> isize {
    call(SYS_MODEM, [handle, MODEM_PRESENT, 0, 0, 0])
}
/// What has arrived from the modem, without waiting.
pub fn modem_read(handle: usize, b: &mut [u8]) -> isize {
    call(
        SYS_MODEM,
        [handle, MODEM_READ, b.as_mut_ptr() as usize, b.len(), 0],
    )
}
pub fn modem_write(handle: usize, b: &[u8]) -> isize {
    call(
        SYS_MODEM,
        [handle, MODEM_WRITE, b.as_ptr() as usize, b.len(), 0],
    )
}

// ---- shipping ------------------------------------------------------------------------
/// Erase everything and restart. `handle` must carry `RIGHT_LOCK`; `pin` is looked at
/// only for a screen with a PIN set. Returns only if refused.
pub fn erase(handle: usize, pin: &[u8]) -> isize {
    call(
        SYS_SHIP,
        [handle, SHIP_ERASE, pin.as_ptr() as usize, pin.len(), 0],
    )
}
/// Install the update file into the spare boot slot: 0 for A, 1 for B, or an error.
pub fn install_update(handle: usize) -> isize {
    call(SYS_SHIP, [handle, SHIP_UPDATE, 0, 0, 0])
}
/// What `install_update` returned, in words.
pub fn describe_update(result: isize) -> &'static str {
    match result {
        0 => "INSTALLED IN A, RESTART",
        1 => "INSTALLED IN B, RESTART",
        E_NOENT => "NO UPDATE FILE",
        E_EXEC => "NOT A GOOD UPDATE",
        E_PERM => "NOT SIGNED BY THE MAKER",
        E_AGAIN => "RESTART FIRST",
        _ => "COULD NOT INSTALL",
    }
}
