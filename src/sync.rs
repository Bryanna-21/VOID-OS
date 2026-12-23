//! The big kernel lock and the console lock. All scheduler, process, memory and storage
//! state is protected by one lock: simple and correct, not yet fine-grained.
use crate::{arch, virt};
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering::*};

/// 0 = free, otherwise 1 + index of the owning CPU.
static BKL: AtomicU32 = AtomicU32::new(0);
static CONSOLE: AtomicU32 = AtomicU32::new(0);
/// Exclusive accesses need cacheable memory, so locking starts once the MMU is on.
pub static LOCKING: AtomicBool = AtomicBool::new(false);

fn acquire(l: &AtomicU32) {
    let me = arch::cpu() as u32 + 1;
    while l.compare_exchange_weak(0, me, Acquire, Relaxed).is_err() {
        core::hint::spin_loop();
    }
}

pub fn kernel_lock() {
    if BKL.load(Relaxed) == arch::cpu() as u32 + 1 {
        // A fault inside the kernel while it holds the lock cannot be recovered.
        LOCKING.store(false, SeqCst);
        kprintln!("NEBULA FATAL: exception inside the kernel");
        arch::describe_fault();
        crate::kernel::poweroff();
    }
    acquire(&BKL);
}

/// Called by the trap return path after it has moved to the next thread's stack.
#[unsafe(no_mangle)]
pub extern "C" fn kernel_unlock() {
    BKL.store(0, Release);
}

/// Run `f` from thread context with IRQs masked and the kernel lock held.
pub fn locked<R>(f: impl FnOnce() -> R) -> R {
    let d = arch::irq_save();
    acquire(&BKL);
    let r = f();
    kernel_unlock();
    arch::irq_restore(d);
    r
}

/// Run `f` with exclusive use of the serial port.
pub fn with_console(f: impl FnOnce()) {
    let d = arch::irq_save();
    let lock = LOCKING.load(Relaxed);
    if lock {
        acquire(&CONSOLE);
    }
    f();
    if lock {
        CONSOLE.store(0, Release);
    }
    arch::irq_restore(d);
}

pub fn print(args: core::fmt::Arguments) {
    with_console(|| {
        use core::fmt::Write;
        let _ = virt::Uart.write_fmt(args);
    });
}
