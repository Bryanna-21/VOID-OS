//! Entry from the loader (boot.S drops EL2 to EL1) and the registers read during boot.
use core::arch::{asm, global_asm};

global_asm!(include_str!("boot.S"));

super::rdsys!(current_el, "CurrentEL");
super::rdsys!(mpidr, "mpidr_el1");
super::rdsys!(tpidr, "tpidr_el1");

pub fn privilege() -> u64 {
    current_el() >> 2
}
/// Affinity value as used by the device tree and the GIC.
pub fn affinity() -> u32 {
    let m = mpidr();
    (m & 0x00ff_ffff) as u32 | ((m >> 32) as u32 & 0xff) << 24
}
pub fn cpu() -> usize {
    tpidr() as usize
}
pub fn set_cpu(n: usize) {
    // SAFETY: TPIDR_EL1 is reserved for this.
    unsafe { asm!("msr tpidr_el1, {0}", in(reg) n as u64, options(nomem, nostack)) };
}
