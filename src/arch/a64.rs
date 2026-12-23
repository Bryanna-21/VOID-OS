//! AArch64 layer: trap frame, 39-bit page tables, timer, GICv3 CPU interface, PSCI, SMP.
use crate::kernel::{Event, FaultKind};
use crate::memory;
use crate::virt::RAM_BASE;
use core::arch::{asm, global_asm};
use nebula_core::fdt::PsciConduit;
use nebula_core::pt::{self, Kind};
use nebula_core::sched::{MAX_CPUS, MAX_THREADS};

global_asm!(include_str!("a64_boot.S"));

pub const NAME: &str = "AArch64";
pub const FRAME_BYTES: usize = 288;
pub const MAX_RAM: u64 = 8 << 30;
pub const HAS_GICV3: bool = true;
pub const ELF_CLASS64: bool = true;
pub const ELF_MACHINE: u16 = 183;
pub const USER_BASE: u64 = 0x40_0000_0000;
pub const USER_HEAP: u64 = USER_BASE + (64 << 20);
pub const USER_END: u64 = USER_BASE + (256 << 20);
/// One 2 MiB region of guarded kernel stacks: per slot 16 KiB unmapped, 16 KiB stack.
const STACKS: u64 = 0x3f_c000_0000;
const PAGE: u64 = 4096;
const GIB: u64 = 1 << 30;

#[repr(C)]
pub struct Frame {
    x: [u64; 31],
    sp_el0: u64,
    elr: u64,
    spsr: u64,
}

impl Frame {
    /// Build the initial context. `user_sp` selects EL0; otherwise EL1h.
    pub fn init(&mut self, entry: usize, arg: usize, exit: usize, user_sp: Option<u64>) {
        self.x[0] = arg as u64;
        self.x[30] = exit as u64;
        self.elr = entry as u64;
        match user_sp {
            Some(sp) => {
                self.sp_el0 = sp;
                self.spsr = 0x0; // EL0t, interrupts enabled
            }
            None => self.spsr = 0x5, // EL1h, interrupts enabled
        }
    }
    pub fn syscall_args(&self) -> (usize, [usize; 5]) {
        let a = |i: usize| self.x[i] as usize;
        (a(8), [a(0), a(1), a(2), a(3), a(4)])
    }
    pub fn set_ret(&mut self, v: isize) {
        self.x[0] = v as u64;
    }
    /// Point back at the `svc` so that the call runs again.
    pub fn restart_syscall(&mut self) {
        self.elr -= 4;
    }
    pub fn skip_instruction(&mut self) {
        self.elr += 4;
    }
    pub fn return_to_caller(&mut self) {
        self.elr = self.x[30];
    }
    pub fn describe(&self) {
        kprintln!("  ELR={:#x} SPSR={:#x}", self.elr, self.spsr);
        describe_fault();
    }
}

pub fn describe_fault() {
    kprintln!("  ESR={:#x} FAR={:#x}", esr(), far());
}

#[unsafe(no_mangle)]
pub extern "C" fn trap_entry(f: *mut Frame, slot: usize) -> *mut Frame {
    let from_user = slot >= 8;
    let ev = match slot {
        5 | 9 => Event::Irq,
        4 | 8 => {
            let e = esr();
            let class = e & 0x3c;
            let fault = |perm: FaultKind| match class {
                0x0c => perm,
                0x04 => FaultKind::Unmapped,
                _ => FaultKind::Other,
            };
            match e >> 26 {
                0x15 => Event::Syscall,
                0x24 | 0x25 => Event::Fault(fault(FaultKind::PermData)),
                0x20 | 0x21 => Event::Fault(fault(FaultKind::PermExec)),
                _ => Event::Fault(FaultKind::Other),
            }
        }
        _ => Event::Fault(FaultKind::Other),
    };
    crate::kernel::on_trap(f, ev, from_user)
}

macro_rules! rdsys {
    ($name:ident, $reg:literal) => {
        pub fn $name() -> u64 {
            let v: u64;
            // SAFETY: read-only system register access at EL1.
            unsafe { asm!(concat!("mrs {0}, ", $reg), out(reg) v, options(nomem, nostack)) };
            v
        }
    };
}
rdsys!(esr, "esr_el1");
rdsys!(far, "far_el1");
rdsys!(sctlr, "sctlr_el1");
rdsys!(current_el, "CurrentEL");
rdsys!(timer_freq, "cntfrq_el0");
rdsys!(mpidr, "mpidr_el1");
rdsys!(tpidr, "tpidr_el1");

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

pub fn protection_ok() -> bool {
    let want = 1 | 1 << 2 | 1 << 12 | 1 << 19; // M C I WXN
    sctlr() & want == want
}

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

pub fn park() -> ! {
    loop {
        // SAFETY: park with interrupts masked.
        unsafe { asm!("msr daifset, #0xf", "wfe", options(nomem, nostack)) };
    }
}

fn cache_line() -> usize {
    let ctr: u64;
    // SAFETY: read CTR_EL0.
    unsafe { asm!("mrs {0}, ctr_el0", out(reg) ctr, options(nomem, nostack)) };
    4 << ((ctr >> 16) & 0xf)
}

/// Write data cache lines back to memory, for readers that have their caches off.
fn clean_dcache(start: usize, len: usize) {
    let line = cache_line();
    let mut a = start & !(line - 1);
    while a < start + len {
        // SAFETY: cache maintenance on mapped kernel memory.
        unsafe { asm!("dc civac, {0}", in(reg) a, options(nostack)) };
        a += line;
    }
    // SAFETY: barrier.
    unsafe { asm!("dsb sy", options(nostack)) };
}

/// Make newly written instructions visible to instruction fetch on every CPU.
pub fn sync_icache(start: usize, len: usize) {
    clean_dcache(start, len);
    // SAFETY: invalidating the instruction cache is always safe.
    unsafe { asm!("ic ialluis", "dsb ish", "isb", options(nostack)) };
}

// ---- secondary CPUs ------------------------------------------------------------------
#[repr(C, align(16))]
struct Stacks([[u8; 16384]; MAX_CPUS]);
#[unsafe(no_mangle)]
static mut SECONDARY_STACKS: Stacks = Stacks([[0; 16384]; MAX_CPUS]);
/// MAIR, TCR, TTBR0, SCTLR bits: read by secondaries with the MMU off.
#[unsafe(no_mangle)]
static mut SECONDARY_MMU: [u64; 4] = [0; 4];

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

// ---- MMU -----------------------------------------------------------------------------
#[repr(C, align(4096))]
struct Table([u64; 512]);
const EMPTY: Table = Table([0; 512]);
static mut L1: Table = EMPTY;
/// Second-level tables for RAM GiB 0 and for a possibly partial last GiB.
static mut RAM_L2: [Table; 2] = [EMPTY; 2];
static mut IMAGE_L3: Table = EMPTY;
static mut STACK_L2: Table = EMPTY;
static mut STACK_L3: Table = EMPTY;
const _: () = assert!(MAX_THREADS * 32768 <= 2 << 20);

unsafe extern "C" {
    static __text_start: u8;
    static __text_end: u8;
    static __rodata_start: u8;
    static __rodata_end: u8;
    static __kernel_start: u8;
    static __kernel_end: u8;
}

fn sym(p: *const u8) -> u64 {
    p as u64
}
pub fn image_start() -> u64 {
    sym(&raw const __kernel_start)
}
pub fn image_end() -> u64 {
    sym(&raw const __kernel_end)
}

/// Build the kernel's identity map (0..1 GiB Device, then RAM) and turn the MMU on. The
/// image uses 4 KiB pages: text R-X, rodata R--, everything else RW- and never executable.
pub fn mmu_init(mem_base: u64, mem_size: u64) -> Result<u64, &'static str> {
    if mem_base != RAM_BASE {
        return Err("unsupported RAM base");
    }
    let size = mem_size.min(MAX_RAM) & !0x1f_ffff;
    if size < 64 << 20 {
        return Err("RAM too small");
    }
    let (ts, te) = (sym(&raw const __text_start), sym(&raw const __text_end));
    let (rs, re) = (sym(&raw const __rodata_start), sym(&raw const __rodata_end));
    // SAFETY: single-CPU early boot, MMU off, tables not yet visible to hardware.
    unsafe {
        let l1 = &mut *(&raw mut L1);
        let l2s = &mut *(&raw mut RAM_L2);
        let l3 = &mut *(&raw mut IMAGE_L3);
        l1.0[0] = pt::block_desc(0, Kind::Device);
        for g in 0..size.div_ceil(GIB) {
            let start = RAM_BASE + g * GIB;
            let full = start + GIB <= RAM_BASE + size;
            l1.0[1 + g as usize] = if g != 0 && full {
                pt::block_desc(start, Kind::Data)
            } else {
                let l2 = &mut l2s[(g != 0) as usize];
                for i in 0..512u64 {
                    let pa = start + i * (2 << 20);
                    l2.0[i as usize] = if pa >= RAM_BASE + size {
                        0
                    } else {
                        pt::block_desc(pa, Kind::Data)
                    };
                }
                if g == 0 {
                    l2.0[0] = pt::table_desc(l3.0.as_ptr() as u64);
                }
                pt::table_desc(l2.0.as_ptr() as u64)
            };
        }
        for p in 0..512u64 {
            let pa = RAM_BASE + p * PAGE;
            let kind = if pa >= ts && pa < te {
                Kind::Text
            } else if pa >= rs && pa < re {
                Kind::Rodata
            } else {
                Kind::Data
            };
            l3.0[p as usize] = pt::page_desc(pa, kind);
        }
        let l2 = &mut *(&raw mut STACK_L2);
        l2.0[0] = pt::table_desc((&raw const STACK_L3) as u64);
        l1.0[(STACKS / GIB) as usize] = pt::table_desc(l2.0.as_ptr() as u64);

        let parange: u64;
        asm!("mrs {0}, id_aa64mmfr0_el1", out(reg) parange, options(nomem, nostack));
        let regs = [
            pt::MAIR,
            pt::tcr(parange & 0xf),
            l1.0.as_ptr() as u64,
            1 | 1 << 2 | 1 << 3 | 1 << 12 | 1 << 19, // M C SA I WXN
        ];
        *(&raw mut SECONDARY_MMU) = regs;
        asm!(
            "msr mair_el1, {mair}",
            "msr tcr_el1, {tcr}",
            "msr ttbr0_el1, {ttbr}",
            "dsb ish",
            "isb",
            "tlbi vmalle1",
            "ic iallu",
            "dsb ish",
            "isb",
            "mrs {t}, sctlr_el1",
            "orr {t}, {t}, {bits}",
            "msr sctlr_el1, {t}",
            "isb",
            mair = in(reg) regs[0],
            tcr = in(reg) regs[1],
            ttbr = in(reg) regs[2],
            bits = in(reg) regs[3],
            t = out(reg) _,
            options(nostack)
        );
    }
    Ok(size)
}

pub fn kernel_stack(slot: usize) -> (usize, usize) {
    let base = STACKS as usize + slot * 32768;
    (base + 16384, base + 32768 - 16)
}

/// Back slot `slot`'s stack with four frames starting at `pa`.
pub fn map_kernel_stack(slot: usize, pa: u64) {
    // SAFETY: invalid-to-valid updates of entries no CPU can be using.
    unsafe {
        let l3 = &mut *(&raw mut STACK_L3);
        for i in 0..4 {
            core::ptr::write_volatile(
                &mut l3.0[slot * 8 + 4 + i],
                pt::page_desc(pa + i as u64 * PAGE, Kind::Data),
            );
        }
        asm!("dsb ishst", "isb", options(nostack));
    }
}

/// Table at physical address `pa` (identity mapped).
fn table(pa: u64) -> &'static mut [u64; 512] {
    // SAFETY: only called with addresses of page-table frames, under the kernel lock.
    unsafe { &mut *(pa as *mut [u64; 512]) }
}

/// A new address space: the kernel mappings plus an empty user region.
pub fn new_space() -> Option<u64> {
    let root = memory::zeroed_frame()?;
    // SAFETY: the kernel's top-level table never changes after boot.
    table(root).copy_from_slice(unsafe { &(&*(&raw const L1)).0 });
    Some(root)
}

const USER_SLOT: usize = (USER_BASE / GIB) as usize;

/// Entry of the next-level table behind `e[i]`, creating it if asked.
fn descend(t: u64, i: usize, create: bool) -> Option<u64> {
    let e = table(t)[i];
    if e & pt::VALID != 0 {
        return Some(e & pt::ADDR_MASK);
    }
    if !create {
        return None;
    }
    let n = memory::zeroed_frame()?;
    table(t)[i] = pt::table_desc(n);
    Some(n)
}

fn user_entry(root: u64, va: u64, create: bool) -> Option<&'static mut u64> {
    if !(USER_BASE..USER_END).contains(&va) {
        return None;
    }
    let l2 = descend(root, USER_SLOT, create)?;
    let l3 = descend(l2, (va >> 21) as usize & 511, create)?;
    Some(&mut table(l3)[(va >> 12) as usize & 511])
}

pub fn map_user(root: u64, va: u64, pa: u64, kind: Kind) -> bool {
    let Some(e) = user_entry(root, va, true) else {
        return false;
    };
    if *e & pt::VALID != 0 {
        return false;
    }
    *e = pt::page_desc(pa, kind);
    // SAFETY: barrier so that the table walker sees the new entry.
    unsafe { asm!("dsb ishst", "isb", options(nostack)) };
    true
}

/// Physical address behind a user virtual address, and whether EL0 may write it.
pub fn translate_user(root: u64, va: u64) -> Option<(u64, bool)> {
    let e = *user_entry(root, va, false)?;
    (e & pt::VALID != 0 && e & pt::AP_EL0 != 0)
        .then(|| ((e & pt::ADDR_MASK) + va % PAGE, e & pt::AP_RO == 0))
}

fn free(pa: u64) {
    if memory::frames().free_contig(pa, 1).is_err() {
        crate::kernel::fatal("page bookkeeping is corrupt");
    }
}

/// Free every user page and table. The space must not be active on any CPU.
pub fn destroy_space(root: u64) {
    if let Some(l2) = descend(root, USER_SLOT, false) {
        for &e2 in table(l2).iter().filter(|e| **e & pt::VALID != 0) {
            let l3 = e2 & pt::ADDR_MASK;
            for &e3 in table(l3).iter().filter(|e| **e & pt::VALID != 0) {
                free(e3 & pt::ADDR_MASK);
            }
            free(l3);
        }
        free(l2);
    }
    free(root);
}

/// Switch address space (0 = kernel only) and clear the EL0-visible thread register so it
/// cannot carry data between processes.
pub fn activate(root: u64) {
    let ttbr = if root == 0 {
        (&raw const L1) as u64
    } else {
        root
    };
    // SAFETY: every space maps the kernel identically.
    unsafe {
        asm!("dsb ish", "msr ttbr0_el1, {0}", "isb", "tlbi vmalle1", "dsb ish", "isb",
             "msr tpidr_el0, xzr", in(reg) ttbr, options(nostack));
    }
}

/// Encoding of a bare "return" instruction, used by the execute-from-data probe.
pub const RETURN_INSN: u32 = 0xd65f_03c0;
