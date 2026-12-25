//! Locks. The big kernel lock protects scheduler, process, memory, device and storage
//! state: simple and correct, not yet fine-grained. `SpinLock` guards the two things
//! used without it, the heap and the console.
use crate::arch;
use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering::*};

/// 0 = free, otherwise 1 + index of the owning CPU.
static BKL: AtomicU32 = AtomicU32::new(0);
/// Exclusive accesses need cacheable memory, so locking starts once the MMU is on. It is
/// switched off again when the kernel is stopping, so that nothing can block the report.
pub static LOCKING: AtomicBool = AtomicBool::new(false);

/// A lock that also masks interrupts on the CPU that holds it.
pub struct SpinLock<T> {
    held: AtomicBool,
    data: UnsafeCell<T>,
}

// SAFETY: `with` gives out the data to one holder at a time.
unsafe impl<T: Send> Sync for SpinLock<T> {}

impl<T> SpinLock<T> {
    pub const fn new(data: T) -> Self {
        SpinLock {
            held: AtomicBool::new(false),
            data: UnsafeCell::new(data),
        }
    }

    /// Run `f` with exclusive use of the data. `f` must not take the same lock again.
    pub fn with<R>(&self, f: impl FnOnce(&mut T) -> R) -> R {
        let d = arch::irq_save();
        let lock = LOCKING.load(Relaxed);
        while lock && self.held.swap(true, Acquire) {
            core::hint::spin_loop();
        }
        // SAFETY: exclusive by the lock, by being the only CPU during early boot, or
        // because the kernel is stopping after a fatal error.
        let r = f(unsafe { &mut *self.data.get() });
        if lock {
            self.held.store(false, Release);
        }
        arch::irq_restore(d);
        r
    }
}

pub fn kernel_lock() {
    let me = arch::cpu() as u32 + 1;
    if BKL.load(Relaxed) == me {
        // A fault inside the kernel while it holds the lock cannot be recovered.
        LOCKING.store(false, SeqCst);
        kprintln!("NEBULA FATAL: exception inside the kernel");
        arch::describe_fault();
        crate::die();
    }
    acquire();
}

fn acquire() {
    let me = arch::cpu() as u32 + 1;
    while BKL.compare_exchange_weak(0, me, Acquire, Relaxed).is_err() {
        core::hint::spin_loop();
    }
}

/// Called by the trap return path after it has moved to the next thread's stack.
#[unsafe(no_mangle)]
pub extern "C" fn kernel_unlock() {
    BKL.store(0, Release);
}

/// Run `f` from thread context with IRQs masked and the kernel lock held.
pub fn locked<R>(f: impl FnOnce() -> R) -> R {
    let d = arch::irq_save();
    acquire();
    let r = f();
    kernel_unlock();
    arch::irq_restore(d);
    r
}
