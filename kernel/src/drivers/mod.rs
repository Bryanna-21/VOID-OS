//! The device drivers the kernel needs today: the screen and touch input, the clock and the disks.
pub mod display;
pub mod pci;
pub mod rtc;
pub mod virtio;
pub mod virtio_blk;
pub mod virtio_net;
pub mod virtio_serial;
