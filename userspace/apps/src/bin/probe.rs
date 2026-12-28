//! Helper program for the self-test: each argument misbehaves or cooperates in one way.
#![cfg_attr(target_os = "none", no_std, no_main)]
use libos::*;

#[cfg(target_arch = "aarch64")]
const KERNEL: usize = 0x4008_0000;
#[cfg(not(target_arch = "aarch64"))]
const KERNEL: usize = 0x4001_0000;

static RODATA: [u32; 4] = [1, 2, 3, 4];

#[inline(never)]
fn recurse(n: usize) -> usize {
    let mut pad = [0u8; 512];
    // SAFETY: a local; volatile keeps the frame alive.
    unsafe { core::ptr::write_volatile(&mut pad[n % 512], n as u8) };
    if n == usize::MAX {
        return 0;
    }
    let r = recurse(n + 1);
    // Reading the frame after the call stops the compiler turning this into a loop.
    // SAFETY: a local.
    r + unsafe { core::ptr::read_volatile(&pad[0]) } as usize
}

/// Server: each request carries a reply endpoint. Replies with every byte plus one.
fn echo() -> usize {
    let mut served = 0;
    loop {
        let mut m = [0u8; MSG_BYTES];
        let h = recv(BOOT_HANDLE, &mut m);
        if h < 0 || h as usize == NO_HANDLE {
            return served;
        }
        for b in &mut m {
            *b = b.wrapping_add(1);
        }
        send(h as usize, &m, NO_HANDLE, 0);
        close(h as usize);
        served += 1;
        if m[0] == 0 {
            return served; // request byte 0xff: shut down
        }
    }
}

fn run(mode: usize) -> usize {
    // SAFETY (all blocks below): deliberately invalid operations; the kernel is expected
    // to kill this process, which is what the test observes.
    match mode {
        1 => echo(),
        2 => unsafe { core::ptr::read_volatile(KERNEL as *const u32) as usize },
        3 => unsafe {
            core::ptr::write_volatile(run as *const () as *mut u32, 0);
            99
        },
        4 => unsafe {
            let mut code = [0u32; 2];
            #[cfg(target_arch = "aarch64")]
            core::ptr::write_volatile(&mut code, [0xd65f_03c0; 2]);
            #[cfg(target_arch = "arm")]
            core::ptr::write_volatile(&mut code, [0xe12f_ff1e; 2]);
            let f: extern "C" fn() = core::mem::transmute(code.as_ptr());
            f();
            99
        },
        5 => unsafe {
            #[cfg(target_arch = "aarch64")]
            core::arch::asm!("msr daifset, #2");
            #[cfg(target_arch = "arm")]
            core::arch::asm!("mrc p15, 0, {0}, c1, c0, 0", out(reg) _);
            99
        },
        6 => recurse(0),
        7 => 42,
        8 => {
            // Busy until the clock has visibly moved: needs no cooperation to be preempted.
            let t = ticks();
            while ticks() < t + 5 {
                core::hint::spin_loop();
            }
            7
        }
        9 => unsafe { core::ptr::read_volatile(8 as *const u32) as usize },
        10 => unsafe {
            core::ptr::write_volatile(RODATA.as_ptr() as *mut u32, 0);
            99
        },
        // Has only what it was given: try to create a file through handle 0.
        11 => (open(BOOT_HANDLE, "intruder", OPEN_CREATE | OPEN_WRITE) == E_PERM) as usize,
        // Never ends: killed while running.
        12 => loop {
            core::hint::spin_loop();
        },
        // Never ends by itself: killed while asleep.
        13 => loop {
            sleep(1_000_000);
        },
        // Waits for a message that cannot come while it holds the only handle, after
        // starting a child of its own: killed while blocked, child and all.
        14 => {
            let child = spawn(BOOT_HANDLE, "sys/probe", NO_HANDLE, 0, 13);
            let mut m = [0u8; MSG_BYTES];
            wait(child as usize);
            recv(BOOT_HANDLE, &mut m);
            100
        }
        _ => 100,
    }
}

entry!(run);

#[cfg(not(target_os = "none"))]
fn main() {}
