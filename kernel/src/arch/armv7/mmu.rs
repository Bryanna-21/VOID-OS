//! Short-descriptor page tables, address spaces, guarded kernel stacks and cache
//! maintenance.
use super::psci::SECONDARY_MMU;
use super::{MAX_RAM, RAM_BASE, STACKS, USER_BASE, USER_END, ctr, mmfr0, sctlr};
use crate::mm as memory;
use core::arch::asm;
use nebula_core::pt::Kind;
use nebula_core::pt32;
use nebula_core::sched::MAX_THREADS;

const PAGE: u64 = 4096;
const MIB: u64 = 1 << 20;

pub fn protection_ok() -> bool {
    let want = 1 | 1 << 2 | 1 << 12 | 1 << 19; // M C I WXN
    sctlr() & want == want
}

/// Write data cache lines back to memory, for readers that have their caches off.
pub(super) fn clean_dcache(start: usize, len: usize) {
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

// ---- MMU -----------------------------------------------------------------------------
#[repr(C, align(16384))]
struct L1([u32; 4096]);
#[repr(C, align(1024))]
#[derive(Clone, Copy)]
struct L2([u32; 256]);
static mut KERNEL_L1: L1 = L1([0; 4096]);
/// Second-level tables for the megabytes that hold the kernel image.
const IMAGE_MIB: usize = 2;
static mut IMAGE_L2: [L2; IMAGE_MIB] = [L2([0; 256]); IMAGE_MIB];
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
/// on. The first 2 MiB (the image) use 4 KiB pages: text R-X, rodata R--, else RW-.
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
            } else if pa < RAM_BASE + IMAGE_MIB as u64 * MIB {
                pt32::table(l2[((pa - RAM_BASE) / MIB) as usize].0.as_ptr() as usize as u32)
            } else if pa < RAM_BASE + size {
                pt32::section(pa as u32, Kind::Data)
            } else {
                0
            };
        }
        for (p, e) in l2.iter_mut().flat_map(|t| t.0.iter_mut()).enumerate() {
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

/// The address of the device registers at `pa..pa + len`. Only what lies below RAM is
/// mapped; these tables cannot reach above 4 GiB.
pub fn map_device(pa: u64, len: u64) -> Option<u64> {
    (pa.checked_add(len)? <= RAM_BASE).then_some(pa)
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
        crate::fatal("page bookkeeping is corrupt");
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
