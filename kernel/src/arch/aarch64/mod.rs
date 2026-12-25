//! AArch64.
mod boot;
mod gic;
mod mmu;
mod psci;
mod userspace;

pub use boot::*;
pub use gic::*;
pub use mmu::*;
pub use psci::*;
pub use userspace::*;

use core::arch::asm;

pub const NAME: &str = "AArch64";
pub const MAX_RAM: u64 = 8 << 30;
pub const ELF_CLASS64: bool = true;
pub const ELF_MACHINE: u16 = 183;
pub const USER_BASE: u64 = 0x40_0000_0000;
pub const USER_HEAP: u64 = USER_BASE + (64 << 20);
pub const USER_END: u64 = USER_BASE + (256 << 20);
/// One 2 MiB region of guarded kernel stacks: per slot 16 KiB unmapped, 16 KiB stack.
const STACKS: u64 = 0x3f_c000_0000;
pub use super::RAM_BASE;
/// Encoding of a bare "return" instruction, used by the execute-from-data probe.
pub const RETURN_INSN: u32 = 0xd65f_03c0;

macro_rules! rdsys {
    ($name:ident, $reg:literal) => {
        pub fn $name() -> u64 {
            let v: u64;
            // SAFETY: read-only system register access at EL1.
            unsafe {
                core::arch::asm!(concat!("mrs {0}, ", $reg), out(reg) v, options(nomem, nostack))
            };
            v
        }
    };
}
use rdsys;
rdsys!(esr, "esr_el1");
rdsys!(far, "far_el1");
rdsys!(sctlr, "sctlr_el1");

pub fn describe_fault() {
    kprintln!("  ESR={:#x} FAR={:#x}", esr(), far());
}

pub fn irq_save() -> usize {
    let d: usize;
    // SAFETY: masks IRQs; restored by irq_restore. Not nomem: acts as a compiler barrier.
    unsafe { asm!("mrs {0}, daif", "msr daifset, #2", out(reg) d, options(nostack)) };
    d
}

pub fn irq_restore(d: usize) {
    if d & 0x80 == 0 {
        // SAFETY: IRQs were enabled when irq_save ran.
        unsafe { asm!("msr daifclr, #2", options(nostack)) };
    }
}

pub fn enable_irqs() {
    // SAFETY: caller has finished the setup the handlers rely on.
    unsafe { asm!("msr daifclr, #2", options(nostack)) };
}

pub fn wfi() {
    // SAFETY: idle instruction.
    unsafe { asm!("wfi", options(nomem, nostack)) };
}

/// System call from a kernel thread.
pub fn syscall(n: usize, a: usize) -> usize {
    let r: usize;
    // SAFETY: SVC re-enters through the vector table; all registers are restored.
    unsafe { asm!("svc #0", in("x8") n, inlateout("x0") a => r, options(nostack)) };
    r
}

pub fn park() -> ! {
    loop {
        // SAFETY: park with interrupts masked.
        unsafe { asm!("msr daifset, #0xf", "wfe", options(nomem, nostack)) };
    }
}
