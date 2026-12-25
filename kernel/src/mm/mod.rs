//! Physical frames and the kernel heap (frame calls require the kernel lock), and, in
//! `vmm`, the address spaces of processes.
pub mod vmm;

use crate::sched::sync::SpinLock;
use core::alloc::{GlobalAlloc, Layout};
use nebula_core::frame::{FrameAlloc, PAGE};
use nebula_core::heap::Heap;

pub const MAX_PHYS: u64 = crate::arch::MAX_RAM;
const BITMAP_WORDS: usize = (MAX_PHYS / PAGE / 64) as usize;
static mut BITMAP: [u64; BITMAP_WORDS] = [0; BITMAP_WORDS];
static mut FRAMES: Option<FrameAlloc<'static>> = None;

/// # Safety
/// Once, on the boot CPU, for RAM that nothing else is using.
pub unsafe fn init(base: u64, frames: usize) -> bool {
    // SAFETY: single CPU; BITMAP is used only through FRAMES afterwards.
    unsafe {
        let bits: &'static mut [u64] = &mut *(&raw mut BITMAP);
        let Ok(fa) = FrameAlloc::new(bits, base, frames) else {
            return false;
        };
        *(&raw mut FRAMES) = Some(fa);
    }
    true
}

pub fn frames() -> &'static mut FrameAlloc<'static> {
    // SAFETY: callers hold the kernel lock or run alone during boot.
    unsafe { (*(&raw mut FRAMES)).as_mut().expect("frames") }
}

/// One zeroed frame.
pub fn zeroed_frame() -> Option<u64> {
    let p = frames().alloc()?;
    // SAFETY: a fresh frame in the identity map.
    unsafe { core::ptr::write_bytes(p as usize as *mut u8, 0, PAGE as usize) };
    Some(p)
}

struct KernelHeap(SpinLock<Owned>);
struct Owned(Heap);
// SAFETY: the heap owns the memory its pointers refer to.
unsafe impl Send for Owned {}

#[global_allocator]
static HEAP: KernelHeap = KernelHeap(SpinLock::new(Owned(Heap::empty())));

// SAFETY: every call is serialised by the lock and served by `Heap`.
unsafe impl GlobalAlloc for KernelHeap {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        self.0.with(|h| h.0.alloc(l))
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        // SAFETY: forwarded from the GlobalAlloc contract.
        self.0.with(|h| unsafe { h.0.dealloc(p, l) })
    }
}

/// Give the heap `bytes` of contiguous frames.
pub fn heap_init(bytes: u64) -> bool {
    let Some(p) = frames().alloc_contig((bytes / PAGE) as usize) else {
        return false;
    };
    // SAFETY: the frames stay allocated to the heap for ever.
    HEAP.0
        .with(|h| unsafe { h.0.init(p as usize as *mut u8, bytes as usize) });
    true
}
