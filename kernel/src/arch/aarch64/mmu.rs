//! Three-level 4 KiB page tables (39-bit addresses), address spaces, guarded kernel stacks
//! and cache maintenance.
use super::psci::SECONDARY_MMU;
use super::{MAX_RAM, RAM_BASE, STACKS, USER_BASE, USER_END, sctlr};
use crate::mm as memory;
use core::arch::asm;
use nebula_core::pt::{self, Kind};
use nebula_core::sched::MAX_THREADS;

const PAGE: u64 = 4096;
const GIB: u64 = 1 << 30;

pub fn protection_ok() -> bool {
    let want = 1 | 1 << 2 | 1 << 12 | 1 << 19; // M C I WXN
    sctlr() & want == want
}

fn cache_line() -> usize {
    let ctr: u64;
    // SAFETY: read CTR_EL0.
    unsafe { asm!("mrs {0}, ctr_el0", out(reg) ctr, options(nomem, nostack)) };
    4 << ((ctr >> 16) & 0xf)
}

/// Write data cache lines back to memory, for readers that have their caches off.
pub(super) fn clean_dcache(start: usize, len: usize) {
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

/// Make the device registers at `pa..pa + len` reachable and return their address. Call
/// only during boot, before the first process (which copies the kernel's table).
pub fn map_device(pa: u64, len: u64) -> Option<u64> {
    if pa.checked_add(len)? <= RAM_BASE {
        return Some(pa); // already mapped
    }
    /// An otherwise unused gigabyte of the kernel's address space.
    const SLOT: u64 = 200;
    if pa / GIB != (pa + len - 1) / GIB {
        return None;
    }
    // SAFETY: single-CPU boot; this adds an entry that nothing uses yet.
    unsafe {
        let l1 = &mut *(&raw mut L1);
        let entry = pt::block_desc(pa / GIB * GIB, Kind::Device);
        if l1.0[SLOT as usize] != 0 && l1.0[SLOT as usize] != entry {
            return None;
        }
        l1.0[SLOT as usize] = entry;
        asm!("dsb ishst", "isb", options(nostack));
    }
    Some(SLOT * GIB + pa % GIB)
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
        crate::fatal("page bookkeeping is corrupt");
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
