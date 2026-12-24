//! Nebula Mobile: AArch64 / ARMv7-A no_std kernel. Host builds only print a hint; build the
//! kernel with ./build.sh.
#![cfg_attr(target_os = "none", no_std, no_main)]
// `&mut *(&raw mut STATIC)` is deliberate: it is how `static mut` is borrowed without the
// `static_mut_refs` hazard. Clippy's suggested rewrite would reintroduce it.
#![allow(clippy::deref_addrof)]

#[cfg(not(target_os = "none"))]
fn main() {
    eprintln!("nebula-mobile is a bare-metal kernel: build it with ./build.sh");
}

#[cfg(target_os = "none")]
extern crate alloc;

#[cfg(target_os = "none")]
macro_rules! kprintln {
    ($($a:tt)*) => { $crate::sync::print(core::format_args!("{}\n", core::format_args!($($a)*))) };
}

#[cfg(all(target_os = "none", target_arch = "aarch64"))]
#[path = "arch/a64.rs"]
mod arch;
#[cfg(all(target_os = "none", target_arch = "arm"))]
#[path = "arch/a32.rs"]
mod arch;
#[cfg(target_os = "none")]
mod display;
#[cfg(target_os = "none")]
mod kernel;
#[cfg(target_os = "none")]
mod memory;
#[cfg(target_os = "none")]
mod process;
#[cfg(target_os = "none")]
mod selftest;
#[cfg(target_os = "none")]
mod storage;
#[cfg(target_os = "none")]
mod sync;
#[cfg(target_os = "none")]
mod syscall;
#[cfg(target_os = "none")]
mod virt;
#[cfg(target_os = "none")]
mod virtio;
#[cfg(target_os = "none")]
mod virtio_blk;
