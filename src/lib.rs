//! Nebula Mobile core: hardware-independent kernel logic. Host-testable.
#![cfg_attr(not(test), no_std)]

pub mod abi;
pub mod bootfmt;
pub mod cap;
pub mod ed25519;
pub mod elf;
pub mod fdt;
pub mod frame;
pub mod fs;
pub mod heap;
pub mod ipc;
pub mod pt;
pub mod pt32;
pub mod sched;
pub mod sha256;
pub mod sha512;
