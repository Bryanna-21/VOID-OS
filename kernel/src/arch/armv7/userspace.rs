//! The switch between the kernel and user mode: the saved register frame and the
//! decoding of exceptions that arrive through the vector table in vectors.S.
use super::{describe_fault, dfsr, ifsr};
use crate::trap::{Event, FaultKind};
use core::arch::global_asm;

global_asm!(include_str!("vectors.S"), options(raw));

pub const FRAME_BYTES: usize = 72;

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
    crate::trap::on_trap(f, ev, from_user)
}
