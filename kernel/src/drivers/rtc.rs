//! The Arm PL031 real-time clock: seconds since 1970, UTC.
use crate::arch;
use core::sync::atomic::{AtomicI32, AtomicUsize, Ordering::SeqCst};

/// Address of the registers, or 0 when the machine has no clock.
static BASE: AtomicUsize = AtomicUsize::new(0);

/// Seconds added to the clock because the time was set by hand.
static SHIFT: AtomicI32 = AtomicI32::new(0);

pub fn set_shift(seconds: i32) {
    SHIFT.store(seconds, SeqCst);
}

/// Call during boot, before the first process.
pub fn init(at: u64) {
    if let Some(base) = arch::map_device(at, 0x1000) {
        BASE.store(base as usize, SeqCst);
    }
}

/// The time now (as set by hand, if it was), or 0 if there is no clock.
pub fn now() -> u32 {
    match BASE.load(SeqCst) {
        0 => 0,
        base => {
            // SAFETY: the mapped data register of the clock, which is its first.
            let clock = unsafe { core::ptr::read_volatile(base as *const u32) };
            clock.saturating_add_signed(SHIFT.load(SeqCst))
        }
    }
}
