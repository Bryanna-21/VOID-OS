//! QEMU `virt`: PL011 console, virtio-mmio disks, PSCI power-off.
//!
//! A port to other hardware provides these same items: `RAM`, `KERNEL_LOAD`, `put`, `find_disk`
//! (something implementing `Sectors`) and `poweroff`.
use crate::bootfmt::{self, SECTOR, Sectors};
use crate::fdt::{BootInfo, PsciConduit};
use crate::virtio_blk::VirtioBlk;
use core::sync::atomic::{AtomicUsize, Ordering::Relaxed};

/// Where the kernel is linked to run.
#[cfg(target_arch = "aarch64")]
pub const KERNEL_LOAD: usize = 0x4008_0000;
#[cfg(target_arch = "arm")]
pub const KERNEL_LOAD: usize = 0x4001_0000;
const DEVICES_END: u64 = 0x4000_0000;
/// Memory where a device tree may be.
pub const RAM: core::ops::Range<usize> = 0x4000_0000..0x8000_0000;

static UART: AtomicUsize = AtomicUsize::new(0x0900_0000);

pub fn set_uart(info: &BootInfo) {
    if let Some(u) = info.uart.filter(|&u| u < DEVICES_END) {
        UART.store(u as usize, Relaxed);
    }
}

pub fn put(b: u8) {
    let u = UART.load(Relaxed);
    for _ in 0..200_000 {
        // SAFETY: PL011 flag and data registers.
        unsafe {
            if core::ptr::read_volatile((u + 0x18) as *const u32) & (1 << 5) == 0 {
                core::ptr::write_volatile(u as *mut u32, b as u32);
                return;
            }
        }
    }
}

impl Sectors for VirtioBlk {
    fn read(&mut self, n: u64, buf: &mut [u8; SECTOR]) -> bool {
        self.transfer(n, buf, false)
    }
    fn write(&mut self, n: u64, buf: &[u8; SECTOR]) -> bool {
        let mut copy = *buf;
        self.transfer(n, &mut copy, true)
    }
}

#[repr(C, align(4096))]
struct Page([u8; 4096]);
static mut QUEUE: Page = Page([0; 4096]);

/// The disk carrying the boot superblock.
pub fn find_disk(info: &BootInfo) -> Option<VirtioBlk> {
    let page = (&raw mut QUEUE) as usize as u64;
    for &a in info.virtio[..info.virtio_count]
        .iter()
        .filter(|&&a| a < DEVICES_END)
    {
        let Some(mut d) = VirtioBlk::probe(a, page) else {
            continue;
        };
        let mut first = [0; SECTOR];
        if d.transfer(0, &mut first, false) && bootfmt::is_boot_disk(&first) {
            return Some(d);
        }
        d.reset();
    }
    None
}

pub fn poweroff(c: PsciConduit) -> ! {
    // SAFETY: PSCI SYSTEM_OFF.
    unsafe {
        #[cfg(target_arch = "aarch64")]
        match c {
            PsciConduit::Hvc => {
                core::arch::asm!("hvc #0", in("x0") 0x8400_0008u64, clobber_abi("C"))
            }
            PsciConduit::Smc => {
                core::arch::asm!("smc #0", in("x0") 0x8400_0008u64, clobber_abi("C"))
            }
            PsciConduit::Absent => {}
        }
        #[cfg(target_arch = "arm")]
        match c {
            PsciConduit::Hvc => core::arch::asm!(".arch_extension virt", "hvc #0",
                in("r0") 0x8400_0008u32, out("r1") _, out("r2") _, out("r3") _),
            PsciConduit::Smc => core::arch::asm!(".arch_extension sec", "smc #0",
                in("r0") 0x8400_0008u32, out("r1") _, out("r2") _, out("r3") _),
            PsciConduit::Absent => {}
        }
    }
    loop {
        core::hint::spin_loop();
    }
}
