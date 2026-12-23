//! ARMv7-A layer: trap frame, short-descriptor page tables, generic timer, PSCI, SMP.
use crate::kernel::{Event, FaultKind};
use crate::memory;
use crate::virt::RAM_BASE;
use core::arch::{asm, global_asm};
use nebula_core::fdt::PsciConduit;
use nebula_core::pt::Kind;
use nebula_core::pt32;
use nebula_core::sched::{MAX_CPUS, MAX_THREADS};

global_asm!(include_str!("a32_boot.S"), options(raw));

pub const NAME: &str = "ARMv7-A";
pub const FRAME_BYTES: usize = 72;
pub const MAX_RAM: u64 = 2 << 30;
pub const HAS_GICV3: bool = false;
pub const ELF_CLASS64: bool = false;
pub const ELF_MACHINE: u16 = 40;
pub const USER_BASE: u64 = 0xd000_0000;
pub const USER_HEAP: u64 = USER_BASE + (64 << 20);
pub const USER_END: u64 = USER_BASE + (256 << 20);
/// Guarded kernel stacks: per slot 16 KiB unmapped, 16 KiB stack. a32_boot.S knows this.
const STACKS: u64 = 0xe000_0000;
/// Encoding of `bx lr`, used by the execute-from-data probe.
pub const RETURN_INSN: u32 = 0xe12f_ff1e;
const PAGE: u64 = 4096;
const MIB: u64 = 1 << 20;

#[repr(C)]
pub struct Frame {
    sp_usr: u32,
    lr_usr: u32,
    r: [u32; 13],
    lr_svc: u32,
    pc: u32,
    cpsr: u32,
}

impl Frame {
    /// Build the initial context. `user_sp` selects PL0 (USR mode); otherwise SVC.
    pub fn init(&mut self, entry: usize, arg: usize, exit: usize, user_sp: Option<u64>) {
        self.r[0] = arg as u32;
        self.pc = entry as u32;
        match user_sp {
            Some(sp) => {
                self.sp_usr = sp as u32;
                self.cpsr = 0x10; // USR, interrupts enabled
            }
            None => {
                self.lr_svc = exit as u32;
                self.cpsr = 0x13; // SVC, interrupts enabled
            }
        }
    }
    pub fn syscall_args(&self) -> (usize, [usize; 5]) {
        let a = |i: usize| self.r[i] as usize;
        (a(7), [a(0), a(1), a(2), a(3), a(4)])
    }
    pub fn set_ret(&mut self, v: isize) {
        self.r[0] = v as u32;
    }
    /// Point back at the `svc` so that the call runs again.
    pub fn restart_syscall(&mut self) {
        self.pc -= 4;
    }
    pub fn skip_instruction(&mut self) {
        self.pc += 4;
    }
    pub fn return_to_caller(&mut self) {
        self.pc = self.lr_svc;
    }
    pub fn describe(&self) {
        kprintln!("  PC={:#x} CPSR={:#x}", self.pc, self.cpsr);
        describe_fault();
    }
}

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

fn classify(fsr: u32, perm: FaultKind) -> FaultKind {
    match (fsr & 0xf) | ((fsr >> 6) & 0x10) {
        13 | 15 => perm,
        5 | 7 => FaultKind::Unmapped,
        _ => FaultKind::Other,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn trap_entry(f: *mut Frame, kind: usize) -> *mut Frame {
    let ev = match kind {
        6 => Event::Irq,
        2 => Event::Syscall,
        4 => Event::Fault(classify(dfsr(), FaultKind::PermData)),
        3 => Event::Fault(classify(ifsr(), FaultKind::PermExec)),
        _ => Event::Fault(FaultKind::Other),
    };
    // SAFETY: f is the frame the vector stub just pushed.
    let from_user = unsafe { (*f).cpsr } & 0x1f == 0x10;
    crate::kernel::on_trap(f, ev, from_user)
}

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

pub fn protection_ok() -> bool {
    let want = 1 | 1 << 2 | 1 << 12 | 1 << 19; // M C I WXN
    sctlr() & want == want
}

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

pub fn park() -> ! {
    loop {
        // SAFETY: park with interrupts masked.
        unsafe { asm!("cpsid aif", "wfi", options(nomem, nostack)) };
    }
}

/// Write data cache lines back to memory, for readers that have their caches off.
fn clean_dcache(start: usize, len: usize) {
    let line = 4usize << ((ctr() >> 16) & 0xf);
    let mut a = start & !(line - 1);
    while a < start + len {
        // SAFETY: DCCIMVAC on mapped kernel memory.
        unsafe { asm!("mcr p15, 0, {0}, c7, c14, 1", in(reg) a, options(nostack)) };
        a += line;
    }
    // SAFETY: barrier.
    unsafe { asm!("dsb", options(nostack)) };
}

/// Make newly written instructions visible to instruction fetch on every CPU.
pub fn sync_icache(start: usize, len: usize) {
    clean_dcache(start, len);
    // SAFETY: ICIALLUIS and BPIALLIS are always safe.
    unsafe {
        asm!("mcr p15, 0, {z}, c7, c1, 0", "mcr p15, 0, {z}, c7, c1, 6", "dsb", "isb",
             z = in(reg) 0u32, options(nostack));
    }
}

// ---- secondary CPUs ------------------------------------------------------------------
#[repr(C, align(16))]
struct Stacks([[u8; 16384]; MAX_CPUS]);
#[unsafe(no_mangle)]
static mut SECONDARY_STACKS: Stacks = Stacks([[0; 16384]; MAX_CPUS]);
/// TTBR0 and the SCTLR bits: read by secondaries with the MMU off.
#[unsafe(no_mangle)]
static mut SECONDARY_MMU: [u32; 2] = [0; 2];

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

// ---- MMU -----------------------------------------------------------------------------
#[repr(C, align(16384))]
struct L1([u32; 4096]);
#[repr(C, align(1024))]
#[derive(Clone, Copy)]
struct L2([u32; 256]);
static mut KERNEL_L1: L1 = L1([0; 4096]);
static mut IMAGE_L2: L2 = L2([0; 256]);
static mut STACK_L2: [L2; 2] = [L2([0; 256]); 2];
const _: () = assert!(MAX_THREADS * 32768 <= 2 << 20);
const SCTLR_BITS: u32 = 1 | 1 << 2 | 1 << 11 | 1 << 12 | 1 << 19 | 1 << 20; // M C Z I WXN UWXN

unsafe extern "C" {
    static __text_start: u8;
    static __text_end: u8;
    static __rodata_start: u8;
    static __rodata_end: u8;
    static __kernel_start: u8;
    static __kernel_end: u8;
}

fn sym(p: *const u8) -> u64 {
    p as usize as u64
}
pub fn image_start() -> u64 {
    sym(&raw const __kernel_start)
}
pub fn image_end() -> u64 {
    sym(&raw const __kernel_end)
}

/// TTBR0 value: inner/outer write-back write-allocate, shareable table walks.
fn ttbr(root: u64) -> u32 {
    root as u32 | 0x4a
}

/// Build the kernel's identity map (0..1 GiB Device sections, then RAM) and turn the MMU
/// on. The first MiB (the image) uses 4 KiB pages: text R-X, rodata R--, else RW-.
pub fn mmu_init(mem_base: u64, mem_size: u64) -> Result<u64, &'static str> {
    if mem_base != RAM_BASE {
        return Err("unsupported RAM base");
    }
    let size = mem_size.min(MAX_RAM) & !(MIB - 1);
    if size < 64 * MIB {
        return Err("RAM too small");
    }
    let (ts, te) = (sym(&raw const __text_start), sym(&raw const __text_end));
    let (rs, re) = (sym(&raw const __rodata_start), sym(&raw const __rodata_end));
    // SAFETY: single-CPU early boot, MMU off, tables not yet visible to hardware.
    let root = unsafe {
        let l1 = &mut *(&raw mut KERNEL_L1);
        let l2 = &mut *(&raw mut IMAGE_L2);
        for (i, e) in l1.0.iter_mut().enumerate() {
            let pa = i as u64 * MIB;
            *e = if pa < RAM_BASE {
                pt32::section(pa as u32, Kind::Device)
            } else if pa == RAM_BASE {
                pt32::table(l2.0.as_ptr() as usize as u32)
            } else if pa < RAM_BASE + size {
                pt32::section(pa as u32, Kind::Data)
            } else {
                0
            };
        }
        for (p, e) in l2.0.iter_mut().enumerate() {
            let pa = RAM_BASE + p as u64 * PAGE;
            let kind = if pa >= ts && pa < te {
                Kind::Text
            } else if pa >= rs && pa < re {
                Kind::Rodata
            } else {
                Kind::Data
            };
            *e = pt32::small_page(pa as u32, kind);
        }
        let stacks = &*(&raw const STACK_L2);
        for (i, t) in stacks.iter().enumerate() {
            l1.0[(STACKS / MIB) as usize + i] = pt32::table(t.0.as_ptr() as usize as u32);
        }
        l1.0.as_ptr() as usize as u64
    };
    // SAFETY: the tables describe an identity map that includes this code.
    unsafe {
        *(&raw mut SECONDARY_MMU) = [ttbr(root), SCTLR_BITS];
        asm!(
            "dsb",
            "mcr p15, 0, {zero}, c2, c0, 2",  // TTBCR
            "mcr p15, 0, {ttbr}, c2, c0, 0",  // TTBR0
            "mcr p15, 0, {dacr}, c3, c0, 0",  // DACR: domain 0 client
            "mcr p15, 0, {zero}, c8, c7, 0",  // TLBIALL
            "mcr p15, 0, {zero}, c7, c5, 0",  // ICIALLU
            "mcr p15, 0, {zero}, c7, c5, 6",  // BPIALL
            "dsb",
            "isb",
            "mrc p15, 0, {t}, c1, c0, 0",
            "orr {t}, {t}, {bits}",
            "mcr p15, 0, {t}, c1, c0, 0",
            "isb",
            zero = in(reg) 0u32,
            ttbr = in(reg) ttbr(root),
            dacr = in(reg) 1u32,
            bits = in(reg) SCTLR_BITS,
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
        let l2 = &mut *(&raw mut STACK_L2);
        for i in 0..4 {
            let page = slot * 8 + 4 + i;
            core::ptr::write_volatile(
                &mut l2[page / 256].0[page % 256],
                pt32::small_page((pa + i as u64 * PAGE) as u32, Kind::Data),
            );
        }
        asm!("dsb", "isb", options(nostack));
    }
}

fn word(table: u64, i: usize) -> &'static mut u32 {
    // SAFETY: only called with page-table addresses and in-range indices, under the
    // kernel lock.
    unsafe { &mut *((table as usize as *mut u32).add(i)) }
}

/// A new address space: the kernel mappings plus an empty user region.
pub fn new_space() -> Option<u64> {
    let root = memory::frames().alloc_aligned(4)?;
    // SAFETY: a fresh 16 KiB block; the kernel's first-level table never changes.
    unsafe {
        core::ptr::copy_nonoverlapping(
            (&raw const KERNEL_L1) as *const u32,
            root as usize as *mut u32,
            4096,
        );
    }
    Some(root)
}

pub fn map_user(root: u64, va: u64, pa: u64, kind: Kind) -> bool {
    if !(USER_BASE..USER_END).contains(&va) {
        return false;
    }
    let e1 = word(root, (va / MIB) as usize);
    if *e1 == 0 {
        let Some(t) = memory::zeroed_frame() else {
            return false;
        };
        // Where the CPU supports it, the kernel can never execute anything in this region.
        let pxn = if mmfr0() & 0xf >= 4 { 1 << 2 } else { 0 };
        *e1 = pt32::table(t as u32) | pxn;
    }
    let e2 = word((*e1 & 0xffff_fc00) as u64, (va / PAGE) as usize & 255);
    if *e2 != 0 {
        return false;
    }
    *e2 = pt32::small_page(pa as u32, kind);
    // SAFETY: barrier so that the table walker sees the new entry.
    unsafe { asm!("dsb", "isb", options(nostack)) };
    true
}

/// Physical address behind a user virtual address, and whether PL0 may write it.
pub fn translate_user(root: u64, va: u64) -> Option<(u64, bool)> {
    if !(USER_BASE..USER_END).contains(&va) {
        return None;
    }
    let e1 = *word(root, (va / MIB) as usize);
    if e1 == 0 {
        return None;
    }
    let e2 = *word((e1 & 0xffff_fc00) as u64, (va / PAGE) as usize & 255);
    let ap = ((e2 >> 4) & 3) | ((e2 >> 9) & 1) << 2;
    (e2 & 2 != 0 && ap & 2 != 0).then(|| ((e2 & 0xffff_f000) as u64 + va % PAGE, ap == 0b011))
}

fn free(pa: u64, n: usize) {
    if memory::frames().free_contig(pa, n).is_err() {
        crate::kernel::fatal("page bookkeeping is corrupt");
    }
}

/// Free every user page and table. The space must not be active on any CPU.
pub fn destroy_space(root: u64) {
    for i in (USER_BASE / MIB) as usize..(USER_END / MIB) as usize {
        let e1 = *word(root, i);
        if e1 == 0 {
            continue;
        }
        let table = (e1 & 0xffff_fc00) as u64;
        for j in 0..256 {
            let e2 = *word(table, j);
            if e2 != 0 {
                free((e2 & 0xffff_f000) as u64, 1);
            }
        }
        free(table, 1);
    }
    free(root, 4);
}

/// Switch address space (0 = kernel only) and clear the PL0-writable thread register.
pub fn activate(root: u64) {
    let root = if root == 0 {
        (&raw const KERNEL_L1) as usize as u64
    } else {
        root
    };
    // SAFETY: every space maps the kernel identically.
    unsafe {
        asm!("dsb", "mcr p15, 0, {t}, c2, c0, 0", "isb",
             "mcr p15, 0, {z}, c8, c7, 0", "mcr p15, 0, {z}, c7, c5, 6", "dsb", "isb",
             "mcr p15, 0, {z}, c13, c0, 2",
             t = in(reg) ttbr(root), z = in(reg) 0u32, options(nostack));
    }
}
