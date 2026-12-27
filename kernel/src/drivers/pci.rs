//! Disks on the PCI Express bus: SD host controllers and UFS. The drivers are in the
//! `drivers/` crate; this gives them registers, memory and a way to wait.
use crate::{arch, mm as memory};
use alloc::boxed::Box;
use alloc::vec::Vec;
use nebula_core::fdt::{BootInfo, Pcie};
use nebula_core::frame::PAGE;
use nebula_drivers::bus::pcie::{Device, Ecam, Window, enumerate};
use nebula_drivers::storage::sdhci::Sdhci;
use nebula_drivers::storage::ufs::{DMA_BYTES, DmaRegion, Ufs};
use nebula_drivers::storage::{BlockDevice, SECTOR};
use nebula_drivers::{Delay, Error, Mmio, Result};

/// Buses looked at.
const MAX_ECAM: u64 = 16 << 20;
/// Mass storage: UFS. System peripheral: SD host.
const CLASS_UFS: u32 = 0x0109;
const CLASS_SD: u32 = 0x0805;

struct Timer;

impl Delay for Timer {
    fn delay_us(&mut self, us: u32) {
        let ticks = arch::timer_freq() * u64::from(us) / 1_000_000 + 1;
        let start = arch::counter();
        while arch::counter().wrapping_sub(start) < ticks {
            core::hint::spin_loop();
        }
    }
}

/// The registers behind a device's first memory region.
fn registers(device: &Device) -> Result<Mmio> {
    let bar = device.bars[0].ok_or(Error::Absent)?;
    let at = arch::map_device(bar.address, bar.size).ok_or(Error::Unsupported)?;
    // SAFETY: a region the bus code just gave this device, mapped as device memory.
    Ok(unsafe { Mmio::new(at as usize) })
}

fn ufs(device: &Device) -> Result<Box<dyn BlockDevice>> {
    let pages = (DMA_BYTES as u64).div_ceil(PAGE) as usize;
    let memory = memory::frames().alloc_contig(pages).ok_or(Error::Invalid)?;
    // SAFETY: fresh frames that are never freed, in the identity map; the bus is
    // coherent on this machine.
    let dma = unsafe { DmaRegion::new(memory as usize as *mut u8, memory) };
    Ok(Box::new(Ufs::new(registers(device)?, Timer, dma)?))
}

fn sd(device: &Device) -> Result<Box<dyn BlockDevice>> {
    Ok(Box::new(Sdhci::new(registers(device)?, Timer)?))
}

fn devices(pcie: &Pcie) -> Vec<Device> {
    let length = pcie.ecam_size.min(MAX_ECAM);
    let Some(at) = arch::map_device(pcie.ecam, length) else {
        kprintln!(
            "pci: configuration space is above 4 GiB, bus not scanned (QEMU: -machine highmem=off)"
        );
        return Vec::new();
    };
    // SAFETY: the mapped configuration space, used only here.
    let mut ecam = unsafe { Ecam::new(Mmio::new(at as usize), (length >> 20) as u16) };
    // Device memory must be in the part of the address space that is mapped.
    let size = pcie
        .window_size
        .min(arch::RAM_BASE.saturating_sub(pcie.window));
    enumerate(&mut ecam, Window::new(pcie.window, size))
}

/// Every disk found on the bus. Call once, during boot.
pub fn disks(info: &BootInfo) -> Vec<Box<dyn BlockDevice>> {
    let mut found = Vec::new();
    let Some(pcie) = info.pcie else {
        return found;
    };
    for device in devices(&pcie) {
        let (name, disk) = match device.class >> 8 {
            CLASS_UFS => ("UFS", ufs(&device)),
            CLASS_SD => ("SD card", sd(&device)),
            _ => continue,
        };
        match disk {
            Ok(d) => {
                let mib = (d.sectors() * SECTOR as u64) >> 20;
                kprintln!("pci: {name}, {mib} MiB");
                found.push(d);
            }
            Err(e) => kprintln!("pci: {name} not usable: {e:?}"),
        }
    }
    found
}
