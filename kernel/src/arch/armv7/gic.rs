//! Interrupts local to each CPU: the generic timer. ARMv7 phones use GICv2, whose
//! registers are all memory mapped (../gic_mmio.rs), so GICv3 is rejected.
use super::cntfrq;
use core::arch::asm;

pub const HAS_GICV3: bool = false;

pub fn timer_freq() -> u64 {
    cntfrq() as u64
}

pub fn counter() -> u64 {
    let (lo, hi): (u32, u32);
    // SAFETY: read CNTPCT.
    unsafe {
        asm!("isb", "mrrc p15, 0, {0}, {1}, c14", out(reg) lo, out(reg) hi, options(nomem, nostack))
    };
    (hi as u64) << 32 | lo as u64
}

pub fn timer_arm(reload: u64) {
    // SAFETY: CNTP_TVAL then CNTP_CTL.ENABLE.
    unsafe {
        asm!("mcr p15, 0, {0}, c14, c2, 0", "mcr p15, 0, {1}, c14, c2, 1", "isb",
             in(reg) reload as u32, in(reg) 1u32, options(nomem, nostack));
    }
}

// ARMv7 phones use GICv2; GICv3 is rejected at boot (HAS_GICV3).
pub fn gic3_cpu_init() -> Result<(), &'static str> {
    Err("GICv3 is not supported on ARMv7")
}
pub fn gic3_ack() -> u32 {
    1023
}
pub fn gic3_eoi(_: u32) {}
