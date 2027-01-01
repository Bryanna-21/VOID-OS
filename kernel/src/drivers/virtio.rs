//! Polled virtqueues on a virtio-mmio (version 2) device, for the GPU, input and network
//! drivers. Each queue's memory is in a single identity-mapped frame.
//! Layout: descriptors @0, available @512, used @1024, driver buffers from @1536.
use core::ptr::{read_volatile, write_volatile};
use core::sync::atomic::{Ordering::SeqCst, fence};

pub const QSIZE: u16 = 32;
pub const NEXT: u16 = 1;
pub const DEVICE_WRITES: u16 = 2;
pub const BUFFERS: usize = 1536;

fn reg_r(base: usize, off: usize) -> u32 {
    // SAFETY: a register of a virtio-mmio slot listed in the device tree.
    unsafe { read_volatile((base + off) as *const u32) }
}
fn reg_w(base: usize, off: usize, v: u32) {
    // SAFETY: as above.
    unsafe { write_volatile((base + off) as *mut u32, v) }
}

/// The device type in this slot, if it is a modern virtio device.
pub fn device_id(base: usize) -> Option<u32> {
    (reg_r(base, 0) == 0x7472_6976 && reg_r(base, 4) == 2).then(|| reg_r(base, 8))
}

pub struct Queue {
    base: usize,
    index: u32,
    pub page: usize,
    offered: u16,
    taken: u16,
}

/// Reset the device and agree on features: version 1, plus whichever of `wanted` (bits
/// 0 to 31) it offers. Returns those agreed.
pub fn negotiate(base: usize, wanted: u32) -> Option<u32> {
    device_id(base)?;
    reg_w(base, 0x70, 0);
    reg_w(base, 0x70, 1 | 2); // ACKNOWLEDGE, DRIVER
    reg_w(base, 0x14, 0);
    let agreed = reg_r(base, 0x10) & wanted;
    reg_w(base, 0x24, 0);
    reg_w(base, 0x20, agreed);
    reg_w(base, 0x14, 1);
    if reg_r(base, 0x10) & 1 == 0 {
        return None; // no VIRTIO_F_VERSION_1
    }
    reg_w(base, 0x24, 1);
    reg_w(base, 0x20, 1);
    reg_w(base, 0x70, 1 | 2 | 8); // FEATURES_OK
    (reg_r(base, 0x70) & 8 != 0).then_some(agreed)
}

/// Let the device use the queues set up since `negotiate`.
pub fn ready(base: usize) {
    reg_w(base, 0x70, 1 | 2 | 8 | 4); // DRIVER_OK
}

/// A byte of the device's own configuration.
pub fn config_byte(base: usize, offset: usize) -> u8 {
    // SAFETY: the configuration space of a virtio-mmio slot.
    unsafe { read_volatile((base + 0x100 + offset) as *const u8) }
}

impl Queue {
    /// Bring the device up with queue 0. `page` is a 4 KiB frame owned from now on.
    pub fn start(base: usize, page: usize) -> Option<Queue> {
        negotiate(base, 0)?;
        let queue = Queue::attach(base, 0, page)?;
        ready(base);
        Some(queue)
    }

    /// Set up queue `index`, between `negotiate` and `ready`.
    pub fn attach(base: usize, index: u32, page: usize) -> Option<Queue> {
        // SAFETY: the whole frame is ours and the device has just been reset.
        unsafe { core::ptr::write_bytes(page as *mut u8, 0, 4096) };
        reg_w(base, 0x30, index);
        if reg_r(base, 0x34) < QSIZE as u32 {
            return None;
        }
        reg_w(base, 0x38, QSIZE as u32);
        for (reg, addr) in [(0x80, page), (0x90, page + 512), (0xa0, page + 1024)] {
            reg_w(base, reg, addr as u32);
            reg_w(base, reg + 4, (addr as u64 >> 32) as u32);
        }
        reg_w(base, 0x44, 1);
        Some(Queue {
            base,
            index,
            page,
            offered: 0,
            taken: 0,
        })
    }

    pub fn describe(&mut self, i: u16, addr: usize, len: u32, flags: u16, next: u16) {
        let d = self.page + (i % QSIZE) as usize * 16;
        // SAFETY: descriptor inside our frame.
        unsafe {
            write_volatile(d as *mut u64, addr as u64);
            write_volatile((d + 8) as *mut u32, len);
            write_volatile((d + 12) as *mut u16, flags);
            write_volatile((d + 14) as *mut u16, next);
        }
    }

    /// Hand the chain starting at descriptor `head` to the device.
    pub fn offer(&mut self, head: u16) {
        let avail = self.page + 512;
        // SAFETY: the available ring inside our frame.
        unsafe {
            write_volatile(
                (avail + 4 + (self.offered % QSIZE) as usize * 2) as *mut u16,
                head,
            );
            fence(SeqCst);
            self.offered = self.offered.wrapping_add(1);
            write_volatile((avail + 2) as *mut u16, self.offered);
        }
        fence(SeqCst);
    }

    pub fn notify(&self) {
        reg_w(self.base, 0x50, self.index);
    }

    /// The head of the next chain the device has finished with.
    pub fn take(&mut self) -> Option<u16> {
        self.take_length().map(|used| used.0)
    }

    /// The same, with the number of bytes the device wrote.
    pub fn take_length(&mut self) -> Option<(u16, u32)> {
        let used = self.page + 1024;
        // SAFETY: the used ring inside our frame.
        unsafe {
            if read_volatile((used + 2) as *const u16) == self.taken {
                return None;
            }
            fence(SeqCst);
            let id = read_volatile((used + 4 + (self.taken % QSIZE) as usize * 8) as *const u32);
            let length =
                read_volatile((used + 8 + (self.taken % QSIZE) as usize * 8) as *const u32);
            self.taken = self.taken.wrapping_add(1);
            Some(((id as u16) % QSIZE, length))
        }
    }
}
