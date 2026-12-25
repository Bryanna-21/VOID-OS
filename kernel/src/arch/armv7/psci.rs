//! Power firmware calls (PSCI): starting the other processors and switching off.
use super::mmu::clean_dcache;
use core::arch::asm;
use nebula_core::fdt::PsciConduit;
use nebula_core::sched::MAX_CPUS;

pub fn psci(c: PsciConduit, fid: u32, a: [u64; 3]) -> u32 {
    let mut r = fid;
    let (a0, a1, a2) = (a[0] as u32, a[1] as u32, a[2] as u32);
    // SAFETY: SMCCC call; r0-r3, r12 and lr are declared clobbered (no VFP on this target).
    unsafe {
        match c {
            PsciConduit::Hvc => {
                asm!(".arch_extension virt", "hvc #0", inout("r0") r, inlateout("r1") a0 => _,
                     inlateout("r2") a1 => _, inlateout("r3") a2 => _, out("r12") _,
                     out("lr") _, options(nostack))
            }
            PsciConduit::Smc => {
                asm!(".arch_extension sec", "smc #0", inout("r0") r, inlateout("r1") a0 => _,
                     inlateout("r2") a1 => _, inlateout("r3") a2 => _, out("r12") _,
                     out("lr") _, options(nostack))
            }
            PsciConduit::Absent => return u32::MAX,
        }
    }
    r
}

// ---- secondary CPUs ------------------------------------------------------------------
#[repr(C, align(16))]
struct Stacks([[u8; 16384]; MAX_CPUS]);
#[unsafe(no_mangle)]
static mut SECONDARY_STACKS: Stacks = Stacks([[0; 16384]; MAX_CPUS]);
/// TTBR0 and the SCTLR bits: read by secondaries with the MMU off.
#[unsafe(no_mangle)]
pub(super) static mut SECONDARY_MMU: [u32; 2] = [0; 2];

unsafe extern "C" {
    fn secondary_entry();
}

pub fn start_cpu(c: PsciConduit, id: u64, index: usize) -> u32 {
    clean_dcache((&raw const SECONDARY_MMU) as usize, 8);
    clean_dcache((&raw const SECONDARY_STACKS) as usize, size_of::<Stacks>());
    psci(
        c,
        0x8400_0003, // CPU_ON (32-bit)
        [
            id,
            secondary_entry as *const () as usize as u64,
            index as u64,
        ],
    )
}
