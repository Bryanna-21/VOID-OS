//! The byte channel to the modem. The kernel only carries bytes; programs speak the
//! modem's language (`libos::modem`). Every call holds the kernel lock.
use crate::drivers::virtio_serial::VirtioSerial;
use nebula_core::fdt::BootInfo;

static mut MODEM: Option<VirtioSerial> = None;

/// Requires the kernel lock (or single-CPU boot).
pub fn channel() -> Option<&'static mut VirtioSerial> {
    // SAFETY: serialised by the caller as documented.
    unsafe { (*(&raw mut MODEM)).as_mut() }
}

pub fn init(info: &BootInfo) {
    if let Some(m) = VirtioSerial::probe(&info.virtio[..info.virtio_count]) {
        kprintln!("modem: serial channel found");
        // SAFETY: single-CPU boot.
        unsafe { *(&raw mut MODEM) = Some(m) };
    }
}
