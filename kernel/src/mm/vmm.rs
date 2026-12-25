//! Each process has its own address space. These functions add pages to one and move
//! bytes across the user/kernel boundary, checking the page table on the way.
//! Requires the kernel lock.
use crate::arch;
use crate::mm;
use crate::sched::{self, Process};
use nebula_core::error::{KernelError, Result};
use nebula_core::frame::PAGE;
use nebula_core::pt::Kind;

/// Memory one process may hold, in pages.
const PAGE_QUOTA: usize = 8192;

/// Map a fresh zeroed page into `p` and return its physical address.
pub fn map_page(p: &mut Process, va: u64, kind: Kind) -> Result<u64> {
    if p.pages >= PAGE_QUOTA {
        return Err(KernelError::NoMemory);
    }
    let pa = mm::zeroed_frame().ok_or(KernelError::NoMemory)?;
    if !arch::map_user(p.root, va, pa, kind) {
        let _ = mm::frames().free_contig(pa, 1);
        return Err(KernelError::NoMemory);
    }
    p.pages += 1;
    Ok(pa)
}

/// Copy between kernel memory and the current process, checking every page against its
/// page table. `to_user` additionally requires the pages to be user-writable.
fn copy(va: u64, buf: *mut u8, len: usize, to_user: bool) -> Result<()> {
    let p = sched::current().ok_or(KernelError::Fault)?;
    if va.checked_add(len as u64).is_none() {
        return Err(KernelError::Fault);
    }
    let mut done = 0;
    while done < len {
        let at = va + done as u64;
        let (pa, writable) = arch::translate_user(p.root, at).ok_or(KernelError::Fault)?;
        if to_user && !writable {
            return Err(KernelError::Fault);
        }
        let n = ((PAGE - at % PAGE) as usize).min(len - done);
        // SAFETY: `pa` is a user frame of this process, reachable through the identity
        // map; `buf` has `len` bytes by the callers below.
        unsafe {
            let user = pa as usize as *mut u8;
            if to_user {
                core::ptr::copy_nonoverlapping(buf.add(done), user, n);
            } else {
                core::ptr::copy_nonoverlapping(user, buf.add(done), n);
            }
        }
        done += n;
    }
    Ok(())
}

pub fn copy_in(va: u64, out: &mut [u8]) -> Result<()> {
    copy(va, out.as_mut_ptr(), out.len(), false)
}

pub fn copy_out(va: u64, data: &[u8]) -> Result<()> {
    copy(va, data.as_ptr() as *mut u8, data.len(), true)
}

/// Fail early, so that a system call with side effects never faults half way.
pub fn check_writable(va: u64, len: usize) -> Result<()> {
    let p = sched::current().ok_or(KernelError::Fault)?;
    let end = va.checked_add(len as u64).ok_or(KernelError::Fault)?;
    let mut at = va;
    while at < end {
        match arch::translate_user(p.root, at) {
            Some((_, true)) => at = (at & !(PAGE - 1)) + PAGE,
            _ => return Err(KernelError::Fault),
        }
    }
    Ok(())
}
