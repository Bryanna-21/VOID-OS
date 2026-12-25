//! ARMv7-A.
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

pub const NAME: &str = "ARMv7-A";
pub const MAX_RAM: u64 = 2 << 30;
pub const ELF_CLASS64: bool = false;
pub const ELF_MACHINE: u16 = 40;
pub const USER_BASE: u64 = 0xd000_0000;
pub const USER_HEAP: u64 = USER_BASE + (64 << 20);
pub const USER_END: u64 = USER_BASE + (256 << 20);
/// Guarded kernel stacks: per slot 16 KiB unmapped, 16 KiB stack. vectors.S knows this.
const STACKS: u64 = 0xe000_0000;
pub use super::RAM_BASE;
/// Encoding of `bx lr`, used by the execute-from-data probe.
pub const RETURN_INSN: u32 = 0xe12f_ff1e;

macro_rules! rdcp {
    ($name:ident, $enc:literal) => {
        pub fn $name() -> u32 {
            let v: u32;
            // SAFETY: read-only CP15 access at PL1.
            unsafe { asm!(concat!("mrc p15, 0, {0}, ", $enc), out(reg) v, options(nomem, nostack)) };
            v
        }
    };
}
rdcp!(dfsr, "c5, c0, 0");
rdcp!(ifsr, "c5, c0, 1");
rdcp!(dfar, "c6, c0, 0");
rdcp!(sctlr, "c1, c0, 0");
rdcp!(mpidr, "c0, c0, 5");
rdcp!(mmfr0, "c0, c1, 4");
rdcp!(tpidr, "c13, c0, 4");
rdcp!(cntfrq, "c14, c0, 0");
rdcp!(ctr, "c0, c0, 1");

pub fn describe_fault() {
    kprintln!("  DFSR={:#x} DFAR={:#x} IFSR={:#x}", dfsr(), dfar(), ifsr());
}

pub fn irq_save() -> usize {
    let d: usize;
    // SAFETY: masks IRQs; restored by irq_restore.
    unsafe { asm!("mrs {0}, cpsr", "cpsid i", out(reg) d, options(nostack)) };
    d
}

pub fn irq_restore(d: usize) {
    if d & 0x80 == 0 {
        // SAFETY: IRQs were enabled when irq_save ran.
        unsafe { asm!("cpsie i", options(nostack)) };
    }
}

pub fn enable_irqs() {
    // SAFETY: caller has finished the setup the handlers rely on.
    unsafe { asm!("cpsie i", options(nostack)) };
}

pub fn wfi() {
    // SAFETY: idle instruction.
    unsafe { asm!("wfi", options(nomem, nostack)) };
}

/// System call from a kernel thread.
pub fn syscall(n: usize, a: usize) -> usize {
    let r: usize;
    // SAFETY: SVC re-enters through the vector table. SVC from SVC mode overwrites
    // lr_svc, so lr is declared clobbered.
    unsafe {
        asm!("svc #0", in("r7") n, inlateout("r0") a => r, out("lr") _, options(nostack));
    }
    r
}

pub fn park() -> ! {
    loop {
        // SAFETY: park with interrupts masked.
        unsafe { asm!("cpsid aif", "wfi", options(nomem, nostack)) };
    }
}
