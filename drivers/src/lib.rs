//! Device drivers. Nothing here touches an address by itself: the system hands each driver
//! its registers, its memory for DMA and a way to wait, so that the same code runs in the
//! kernel and, against simulated devices, in tests on the development machine.
//!
//! Only PCIe, SDHCI and UFS have been run against an emulated device (QEMU). The other
//! drivers follow their specifications and have not met real hardware.
#![cfg_attr(not(test), no_std)]

extern crate alloc;

pub mod bus;
pub mod display;
pub mod input;
pub mod net;
pub mod power;
pub mod storage;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The device did not answer in time.
    Timeout,
    /// An I2C address or byte was not acknowledged.
    Nack,
    /// The device reported a failure; the value is its own status code.
    Device(u32),
    /// Nothing is there.
    Absent,
    /// The device sent something that makes no sense.
    Protocol,
    /// The caller asked for something impossible.
    Invalid,
    Unsupported,
}

pub type Result<T> = core::result::Result<T, Error>;

/// Waiting, provided by the system.
pub trait Delay {
    fn delay_us(&mut self, us: u32);
}

/// A device's register block. Offsets are in bytes.
pub trait Registers {
    fn read8(&mut self, offset: usize) -> u8;
    fn read16(&mut self, offset: usize) -> u16;
    fn read32(&mut self, offset: usize) -> u32;
    fn write8(&mut self, offset: usize, value: u8);
    fn write16(&mut self, offset: usize, value: u16);
    fn write32(&mut self, offset: usize, value: u32);
}

/// Memory-mapped registers.
pub struct Mmio(usize);

impl Mmio {
    /// # Safety
    /// `base` must be a device's register block, mapped as device memory and used by
    /// nothing else for as long as the value lives.
    pub unsafe fn new(base: usize) -> Self {
        Mmio(base)
    }
}

macro_rules! access {
    ($read:ident, $write:ident, $t:ty) => {
        fn $read(&mut self, offset: usize) -> $t {
            // SAFETY: promised by the caller of `Mmio::new`.
            unsafe { core::ptr::read_volatile((self.0 + offset) as *const $t) }
        }
        fn $write(&mut self, offset: usize, value: $t) {
            // SAFETY: as above.
            unsafe { core::ptr::write_volatile((self.0 + offset) as *mut $t, value) }
        }
    };
}

impl Registers for Mmio {
    access!(read8, write8, u8);
    access!(read16, write16, u16);
    access!(read32, write32, u32);
}

/// Poll `ready` every 10 µs for at most `timeout_us`.
pub(crate) fn wait_for(
    delay: &mut impl Delay,
    timeout_us: u32,
    mut ready: impl FnMut() -> Result<bool>,
) -> Result<()> {
    for _ in 0..=timeout_us / 10 {
        if ready()? {
            return Ok(());
        }
        delay.delay_us(10);
    }
    Err(Error::Timeout)
}

#[cfg(test)]
pub(crate) mod testing {
    pub struct NoDelay;
    impl super::Delay for NoDelay {
        fn delay_us(&mut self, _: u32) {}
    }
}
