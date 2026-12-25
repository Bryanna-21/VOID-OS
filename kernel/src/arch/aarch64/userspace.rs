//! The switch between the kernel and EL0: the saved register frame and the decoding of
//! exceptions that arrive through the vector table in vectors.S.
use super::{describe_fault, esr};
use crate::trap::{Event, FaultKind};
use core::arch::global_asm;

global_asm!(include_str!("vectors.S"));

pub const FRAME_BYTES: usize = 288;

#[repr(C)]
pub struct Frame {
    x: [u64; 31],
    sp_el0: u64,
    elr: u64,
    spsr: u64,
}

impl Frame {
    /// Build the initial context. `user_sp` selects EL0; otherwise EL1h.
    pub fn init(&mut self, entry: usize, arg: usize, exit: usize, user_sp: Option<u64>) {
        self.x[0] = arg as u64;
        self.x[30] = exit as u64;
        self.elr = entry as u64;
        match user_sp {
            Some(sp) => {
                self.sp_el0 = sp;
                self.spsr = 0x0; // EL0t, interrupts enabled
            }
            None => self.spsr = 0x5, // EL1h, interrupts enabled
        }
    }
    pub fn syscall_args(&self) -> (usize, [usize; 5]) {
        let a = |i: usize| self.x[i] as usize;
        (a(8), [a(0), a(1), a(2), a(3), a(4)])
    }
    pub fn set_ret(&mut self, v: isize) {
        self.x[0] = v as u64;
    }
    /// Point back at the `svc` so that the call runs again.
    pub fn restart_syscall(&mut self) {
        self.elr -= 4;
    }
    pub fn skip_instruction(&mut self) {
        self.elr += 4;
    }
    pub fn return_to_caller(&mut self) {
        self.elr = self.x[30];
    }
    pub fn describe(&self) {
        kprintln!("  ELR={:#x} SPSR={:#x}", self.elr, self.spsr);
        describe_fault();
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn trap_entry(f: *mut Frame, slot: usize) -> *mut Frame {
    let from_user = slot >= 8;
    let ev = match slot {
        5 | 9 => Event::Irq,
        4 | 8 => {
            let e = esr();
            let class = e & 0x3c;
            let fault = |perm: FaultKind| match class {
                0x0c => perm,
                0x04 => FaultKind::Unmapped,
                _ => FaultKind::Other,
            };
            match e >> 26 {
                0x15 => Event::Syscall,
                0x24 | 0x25 => Event::Fault(fault(FaultKind::PermData)),
                0x20 | 0x21 => Event::Fault(fault(FaultKind::PermExec)),
                _ => Event::Fault(FaultKind::Other),
            }
        }
        _ => Event::Fault(FaultKind::Other),
    };
    crate::trap::on_trap(f, ev, from_user)
}
