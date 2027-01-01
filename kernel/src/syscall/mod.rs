//! System call entry. Runs in trap context with the kernel lock held. `table` says which
//! function serves which number; `handlers` holds the functions.
mod handlers;
mod net;
mod table;

use crate::arch::{self, Frame};
use crate::sched::{self, cpu};
use nebula_core::error::KernelError;

/// What a handler wants done with the calling thread.
pub enum Out {
    Value(usize),
    /// Put the thread to sleep on an event and run the system call again when woken.
    Block,
    Yield,
    /// Sleep for this many timer ticks.
    Sleep(u64),
    Exit(usize),
}

pub fn dispatch(f: *mut Frame, fr: &mut Frame, from_user: bool) -> *mut Frame {
    let (n, a) = fr.syscall_args();
    // Most calls act on a process's own memory and handles, which kernel threads lack.
    let result = match table::lookup(n) {
        Some(e) if from_user || !e.user_only => (e.handler)(a),
        _ => Err(KernelError::Invalid),
    };
    match result {
        Ok(Out::Value(v)) => {
            fr.set_ret(v as isize);
            f
        }
        Ok(Out::Block) => {
            fr.restart_syscall();
            sched::scheduler().block_current(arch::cpu());
            cpu::reschedule(f)
        }
        Ok(Out::Yield) => cpu::reschedule(f),
        Ok(Out::Sleep(ticks)) => {
            fr.set_ret(0);
            sched::scheduler().sleep_current(arch::cpu(), ticks);
            cpu::reschedule(f)
        }
        Ok(Out::Exit(code)) => {
            sched::exit(code);
            cpu::reschedule(f)
        }
        Err(e) => {
            fr.set_ret(e.code());
            f
        }
    }
}
