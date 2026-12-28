//! What happens on an interrupt, system call or fault. The assembly stubs call
//! `on_trap` and resume whatever frame it returns.
use crate::arch::{self, Frame, TIMER_PPI};
use crate::sched::{self, cpu, sync};
use crate::syscall;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering::SeqCst};
use nebula_core::abi::{STATUS_FAULT, STATUS_KILLED};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FaultKind {
    PermData = 1,
    PermExec = 2,
    Other = 3,
    Unmapped = 4,
}
pub enum Event {
    Irq,
    Syscall,
    Fault(FaultKind),
}

/// The self-test sets this before an access that must fault.
pub static EXPECT_FAULT: AtomicBool = AtomicBool::new(false);
pub static FAULT_SEEN: AtomicU64 = AtomicU64::new(0);

/// Takes the kernel lock; the assembly return path releases it.
pub fn on_trap(f: *mut Frame, ev: Event, from_user: bool) -> *mut Frame {
    sync::kernel_lock();
    let mut next = handle(f, ev, from_user);
    // A killed process gets no further instructions, whether it was interrupted just now
    // or has just been chosen to run.
    while sched::current().is_some_and(|p| p.doomed) {
        sched::exit(STATUS_KILLED);
        next = cpu::reschedule(next);
    }
    next
}

fn handle(f: *mut Frame, ev: Event, from_user: bool) -> *mut Frame {
    // SAFETY: f is the frame the vector stub just pushed on the current kernel stack.
    let fr = unsafe { &mut *f };
    match ev {
        Event::Irq => {
            let g = cpu::gic();
            let id = g.ack();
            if id >= 1020 {
                return f; // spurious
            }
            if id == TIMER_PPI {
                arch::timer_arm(cpu::tick_reload());
                g.eoi(id);
                sched::scheduler().tick(arch::cpu());
                return cpu::reschedule(f);
            }
            g.eoi(id);
            f
        }
        Event::Syscall => syscall::dispatch(f, fr, from_user),
        Event::Fault(kind) => {
            if from_user {
                // A faulting process is terminated; the kernel carries on.
                sched::exit(STATUS_FAULT | kind as usize);
                return cpu::reschedule(f);
            }
            if kind != FaultKind::Other && EXPECT_FAULT.swap(false, SeqCst) {
                FAULT_SEEN.store(kind as u64, SeqCst);
                match kind {
                    FaultKind::PermExec => fr.return_to_caller(),
                    _ => fr.skip_instruction(),
                }
                return f;
            }
            sync::LOCKING.store(false, SeqCst);
            kprintln!("NEBULA FATAL: unexpected kernel exception");
            fr.describe();
            crate::die()
        }
    }
}
