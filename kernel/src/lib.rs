//! Nebula Mobile core: hardware-independent kernel logic. Host-testable.
//! The files live beside the kernel code of the same subsystem.
#![cfg_attr(not(test), no_std)]

#[path = "syscall/abi.rs"]
pub mod abi;
pub mod bootfmt;
pub mod calendar;
#[path = "ipc/cap.rs"]
pub mod cap;
pub mod ed25519;
#[path = "loader/elf.rs"]
pub mod elf;
pub mod error;
pub mod fdt;
#[path = "mm/frame.rs"]
pub mod frame;
pub mod gfx;
#[path = "mm/heap.rs"]
pub mod heap;
#[path = "ipc/queue.rs"]
pub mod ipc;
pub mod netstack;
pub mod package;
pub mod pinlock;
#[path = "mm/pt.rs"]
pub mod pt;
#[path = "mm/pt32.rs"]
pub mod pt32;
#[path = "sched/task.rs"]
pub mod sched;
pub mod sha256;
pub mod sha512;
pub mod textlog;
pub mod touch;
