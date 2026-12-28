//! The Arm PL031 real-time clock: seconds since 1970, UTC.
use crate::arch;
use core::sync::atomic::{AtomicUsize, Ordering::SeqCst};

/// Address of the registers, or 0 when the machine has no clock.
static BASE: AtomicUsize = AtomicUsize::new(0);

/// Call during boot, before the first process.
pub fn init(at: u64) {
    if let Some(base) = arch::map_device(at, 0x1000) {
        BASE.store(base as usize, SeqCst);
    }
}

/// The time now, or 0 if there is no clock.
pub fn now() -> u32 {
    match BASE.load(SeqCst) {
        0 => 0,
        // SAFETY: the mapped data register of the clock, which is its first.
        base => unsafe { core::ptr::read_volatile(base as *const u32) },
    }
}
