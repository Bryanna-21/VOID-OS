//! Power firmware calls (PSCI): starting the other processors and switching off.
use super::mmu::clean_dcache;
use core::arch::asm;
use nebula_core::fdt::PsciConduit;
use nebula_core::sched::MAX_CPUS;

pub fn psci(c: PsciConduit, fid: u32, a: [u64; 3]) -> u32 {
    let mut r = fid as u64;
    // SAFETY: SMCCC call; clobber_abi covers registers the firmware may use.
    unsafe {
        match c {
            PsciConduit::Hvc => asm!("hvc #0", inout("x0") r, in("x1") a[0], in("x2") a[1],
                                     in("x3") a[2], clobber_abi("C"), options(nostack)),
            PsciConduit::Smc => asm!("smc #0", inout("x0") r, in("x1") a[0], in("x2") a[1],
                                     in("x3") a[2], clobber_abi("C"), options(nostack)),
            PsciConduit::Absent => return u32::MAX,
        }
    }
    r as u32
}

// ---- secondary CPUs ------------------------------------------------------------------
#[repr(C, align(16))]
struct Stacks([[u8; 16384]; MAX_CPUS]);
#[unsafe(no_mangle)]
static mut SECONDARY_STACKS: Stacks = Stacks([[0; 16384]; MAX_CPUS]);
/// MAIR, TCR, TTBR0, SCTLR bits: read by secondaries with the MMU off.
#[unsafe(no_mangle)]
pub(super) static mut SECONDARY_MMU: [u64; 4] = [0; 4];

unsafe extern "C" {
    fn secondary_entry();
}

pub fn start_cpu(c: PsciConduit, id: u64, index: usize) -> u32 {
    clean_dcache((&raw const SECONDARY_MMU) as usize, 32);
    clean_dcache((&raw const SECONDARY_STACKS) as usize, size_of::<Stacks>());
    psci(
        c,
        0xc400_0003, // CPU_ON (64-bit)
        [id, secondary_entry as *const () as u64, index as u64],
    )
}
