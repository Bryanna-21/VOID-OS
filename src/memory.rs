//! Physical frames and the kernel heap. Frame calls require the kernel lock.
use crate::sync;
use core::alloc::{GlobalAlloc, Layout};
use core::cell::UnsafeCell;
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

struct KernelHeap(UnsafeCell<Heap>);
// SAFETY: every access is under `LOCK`.
unsafe impl Sync for KernelHeap {}

#[global_allocator]
static HEAP: KernelHeap = KernelHeap(UnsafeCell::new(Heap::empty()));
static LOCK: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

fn with_heap<R>(f: impl FnOnce(&mut Heap) -> R) -> R {
    use core::sync::atomic::Ordering::*;
    let d = crate::arch::irq_save();
    let lock = sync::LOCKING.load(Relaxed);
    while lock && LOCK.swap(true, Acquire) {
        core::hint::spin_loop();
    }
    // SAFETY: exclusive by the lock (or single-CPU boot).
    let r = f(unsafe { &mut *HEAP.0.get() });
    LOCK.store(false, Release);
    crate::arch::irq_restore(d);
    r
}

unsafe impl GlobalAlloc for KernelHeap {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        with_heap(|h| h.alloc(l))
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        // SAFETY: forwarded from the GlobalAlloc contract.
        with_heap(|h| unsafe { h.dealloc(p, l) })
    }
}

/// Give the heap `bytes` of contiguous frames.
pub fn heap_init(bytes: u64) -> bool {
    let Some(p) = frames().alloc_contig((bytes / PAGE) as usize) else {
        return false;
    };
    // SAFETY: the frames stay allocated to the heap for ever.
    with_heap(|h| unsafe { h.init(p as usize as *mut u8, bytes as usize) });
    true
}
