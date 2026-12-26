//! Entry from the loader (boot.S leaves HYP mode) and the registers read during boot.
use super::{mpidr, tpidr};
use core::arch::{asm, global_asm};

global_asm!(include_str!("boot.S"), options(raw));

pub fn privilege() -> u64 {
    let v: u32;
    // SAFETY: read CPSR.
    unsafe { asm!("mrs {0}, cpsr", out(reg) v, options(nomem, nostack)) };
    if v & 0x1f == 0x13 { 1 } else { 0 }
}
pub fn affinity() -> u32 {
    mpidr() & 0x00ff_ffff
}
pub fn cpu() -> usize {
    tpidr() as usize
}
pub fn set_cpu(n: usize) {
    // SAFETY: TPIDRPRW is reserved for this.
    unsafe { asm!("mcr p15, 0, {0}, c13, c0, 4", in(reg) n as u32, options(nomem, nostack)) };
}
