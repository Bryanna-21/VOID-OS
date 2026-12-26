//! Everything that depends on the processor. The rest of the kernel uses only the names
//! re-exported here.
pub mod gic_mmio;
pub use gic_mmio::Gic;

#[cfg(target_arch = "aarch64")]
mod aarch64;
#[cfg(target_arch = "aarch64")]
pub use aarch64::*;

#[cfg(target_arch = "arm")]
mod armv7;
#[cfg(target_arch = "arm")]
pub use armv7::*;

/// Start of RAM on QEMU's `virt` machine; devices are below it.
pub const RAM_BASE: u64 = 0x4000_0000;
/// Interrupt number of the per-CPU timer.
pub const TIMER_PPI: u32 = 30;
