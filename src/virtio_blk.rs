//! virtio-mmio (version 2) block driver: one request at a time, polled. Shared by the
//! kernel and the bootloader, so it depends only on `core`. Legacy devices are ignored.
use core::sync::atomic::{Ordering::SeqCst, fence};

fn mmio_r(a: usize) -> u32 {
    // SAFETY: callers pass registers of a device in the MMIO window.
    unsafe { core::ptr::read_volatile(a as *const u32) }
}
fn mmio_w(a: usize, v: u32) {
    // SAFETY: callers pass registers of a device in the MMIO window.
    unsafe { core::ptr::write_volatile(a as *mut u32, v) }
}

// ---- virtio block (virtio-mmio version 2, one request at a time, polled) -------------
const QSIZE: u16 = 8;

pub struct VirtioBlk {
    base: usize,
    /// One frame: descriptors @0, avail @256, used @512, request header @1024,
    /// status @1040, data bounce buffer @2048.
    page: usize,
    seen: u16,
    pub sectors: u64,
}

impl VirtioBlk {
    /// Stop the device so that another may reuse the queue page.
    pub fn reset(&mut self) {
        mmio_w(self.base + 0x70, 0);
    }

    /// `page` is a 4 KiB aligned frame owned by the driver.
    pub fn probe(base: u64, page: u64) -> Option<VirtioBlk> {
        let b = base as usize;
        if mmio_r(b) != 0x7472_6976 || mmio_r(b + 8) != 2 {
            return None;
        }
        if mmio_r(b + 4) != 2 {
            return None;
        }
        let status = |v: u32| mmio_w(b + 0x70, v);
        status(0);
        // The page may have served another device; a stale used index would make the
        // first request appear complete before the device had answered it.
        // SAFETY: the whole frame is ours and no device is using it now.
        unsafe { core::ptr::write_bytes(page as usize as *mut u8, 0, 4096) };
        status(1 | 2); // ACKNOWLEDGE, DRIVER
        mmio_w(b + 0x24, 0);
        mmio_w(b + 0x20, 0);
        mmio_w(b + 0x14, 1);
        if mmio_r(b + 0x10) & 1 == 0 {
            return None; // no VIRTIO_F_VERSION_1
        }
        mmio_w(b + 0x24, 1);
        mmio_w(b + 0x20, 1);
        status(1 | 2 | 8); // FEATURES_OK
        if mmio_r(b + 0x70) & 8 == 0 {
            return None;
        }
        mmio_w(b + 0x30, 0);
        if mmio_r(b + 0x34) < QSIZE as u32 {
            return None;
        }
        mmio_w(b + 0x38, QSIZE as u32);
        let p = page as usize;
        for (reg, addr) in [(0x80, p), (0x90, p + 256), (0xa0, p + 512)] {
            mmio_w(b + reg, addr as u32);
            mmio_w(b + reg + 4, (addr as u64 >> 32) as u32);
        }
        mmio_w(b + 0x44, 1);
        status(1 | 2 | 8 | 4); // DRIVER_OK
        let sectors = mmio_r(b + 0x100) as u64 | (mmio_r(b + 0x104) as u64) << 32;
        Some(VirtioBlk {
            base: b,
            page: p,
            seen: 0,
            sectors,
        })
    }

    fn desc(&self, i: usize, addr: usize, len: u32, flags: u16, next: u16) {
        // SAFETY: descriptor i < QSIZE inside our own frame.
        unsafe {
            let d = self.page + i * 16;
            core::ptr::write_volatile(d as *mut u64, addr as u64);
            core::ptr::write_volatile((d + 8) as *mut u32, len);
            core::ptr::write_volatile((d + 12) as *mut u16, flags);
            core::ptr::write_volatile((d + 14) as *mut u16, next);
        }
    }

    /// Transfer one 512-byte sector. Returns false on device error or timeout.
    pub fn transfer(&mut self, sector: u64, buf: &mut [u8; 512], write: bool) -> bool {
        let (hdr, st, data) = (self.page + 1024, self.page + 1040, self.page + 2048);
        // SAFETY: fixed offsets inside our frame; the device is idle between requests.
        unsafe {
            core::ptr::write_volatile(hdr as *mut [u32; 2], [write as u32, 0]);
            core::ptr::write_volatile((hdr + 8) as *mut u64, sector);
            core::ptr::write_volatile(st as *mut u8, 0xff);
            if write {
                core::ptr::copy_nonoverlapping(buf.as_ptr(), data as *mut u8, 512);
            }
        }
        self.desc(0, hdr, 16, 1, 1);
        self.desc(1, data, 512, 1 | if write { 0 } else { 2 }, 2);
        self.desc(2, st, 1, 2, 0);
        let avail = self.page + 256;
        // SAFETY: the avail ring inside our frame.
        unsafe {
            core::ptr::write_volatile(
                (avail + 4 + (self.seen % QSIZE) as usize * 2) as *mut u16,
                0,
            );
            fence(SeqCst);
            core::ptr::write_volatile((avail + 2) as *mut u16, self.seen.wrapping_add(1));
        }
        fence(SeqCst);
        mmio_w(self.base + 0x50, 0);
        self.seen = self.seen.wrapping_add(1);
        for _ in 0..100_000_000u32 {
            // SAFETY: the used index inside our frame.
            if unsafe { core::ptr::read_volatile((self.page + 514) as *const u16) } == self.seen {
                fence(SeqCst);
                // SAFETY: status and data are owned by us again.
                unsafe {
                    if core::ptr::read_volatile(st as *const u8) != 0 {
                        return false;
                    }
                    if !write {
                        core::ptr::copy_nonoverlapping(data as *const u8, buf.as_mut_ptr(), 512);
                    }
                }
                return true;
            }
            core::hint::spin_loop();
        }
        false
    }
}
