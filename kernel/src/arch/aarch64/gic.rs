//! Interrupts local to each CPU: the generic timer and the GICv3 system registers. The
//! memory-mapped parts of GICv2 and GICv3 are in ../gic_mmio.rs.
use core::arch::asm;

pub const HAS_GICV3: bool = true;

super::rdsys!(timer_freq, "cntfrq_el0");

pub fn counter() -> u64 {
    let v: u64;
    // SAFETY: read-only counter.
    unsafe { asm!("isb", "mrs {0}, cntpct_el0", out(reg) v, options(nomem, nostack)) };
    v
}

pub fn timer_arm(reload: u64) {
    // SAFETY: programs the EL1 physical timer: TVAL then ENABLE.
    unsafe {
        asm!("msr cntp_tval_el0, {0}", "msr cntp_ctl_el0, {1}", "isb",
             in(reg) reload, in(reg) 1u64, options(nomem, nostack));
    }
}

pub fn gic3_cpu_init() -> Result<(), &'static str> {
    let sre: u64;
    // SAFETY: GIC system registers, present when the DT reports GICv3.
    unsafe {
        asm!("mrs {0}, S3_0_C12_C12_5", "orr {0}, {0}, #1", "msr S3_0_C12_C12_5, {0}", "isb",
             "mrs {0}, S3_0_C12_C12_5", out(reg) sre, options(nostack));
        if sre & 1 == 0 {
            return Err("GICv3 system registers are unavailable");
        }
        asm!("msr S3_0_C4_C6_0, {p}", "msr S3_0_C12_C12_7, {e}", "isb",
             p = in(reg) 0xffu64, e = in(reg) 1u64, options(nostack));
    }
    Ok(())
}
pub fn gic3_ack() -> u32 {
    let v: u64;
    // SAFETY: ICC_IAR1_EL1.
    unsafe { asm!("mrs {0}, S3_0_C12_C12_0", "dsb sy", out(reg) v, options(nostack)) };
    v as u32 & 0xff_ffff
}
pub fn gic3_eoi(id: u32) {
    // SAFETY: ICC_EOIR1_EL1.
    unsafe { asm!("msr S3_0_C12_C12_1, {0}", "isb", in(reg) id as u64, options(nostack)) };
}
