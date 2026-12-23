//! Platform devices found through the device tree: PL011 UART, GICv2 / GICv3, and the
//! virtio-mmio block device. Verified on QEMU's `virt` machine.
use core::fmt;
use core::sync::atomic::{AtomicUsize, Ordering::*, fence};

pub const RAM_BASE: u64 = 0x4000_0000;
pub const TIMER_PPI: u32 = 30;

/// Replaced by the address in the device tree as soon as it has been parsed.
static UART: AtomicUsize = AtomicUsize::new(0x0900_0000);

fn mmio_r(a: usize) -> u32 {
    // SAFETY: callers pass registers inside the Device-mapped MMIO window.
    unsafe { core::ptr::read_volatile(a as *const u32) }
}
fn mmio_w(a: usize, v: u32) {
    // SAFETY: callers pass registers inside the Device-mapped MMIO window.
    unsafe { core::ptr::write_volatile(a as *mut u32, v) }
}

pub fn uart_init(base: u64) {
    let u = base as usize;
    UART.store(u, Relaxed);
    mmio_w(u + 0x30, 0);
    mmio_w(u + 0x44, 0x7ff);
    mmio_w(u + 0x24, 13);
    mmio_w(u + 0x28, 1);
    mmio_w(u + 0x2c, 0x70);
    mmio_w(u + 0x30, 0x301);
}

pub fn uart_put(b: u8) {
    let u = UART.load(Relaxed);
    for _ in 0..200_000 {
        if mmio_r(u + 0x18) & (1 << 5) == 0 {
            mmio_w(u, b as u32);
            return;
        }
    }
}

pub fn uart_get() -> Option<u8> {
    let u = UART.load(Relaxed);
    (mmio_r(u + 0x18) & (1 << 4) == 0).then(|| mmio_r(u) as u8)
}

pub struct Uart;
impl fmt::Write for Uart {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        for b in s.bytes() {
            if b == b'\n' {
                uart_put(b'\r');
            }
            uart_put(b);
        }
        Ok(())
    }
}

// ---- interrupt controller ------------------------------------------------------------
#[derive(Clone, Copy)]
pub enum Gic {
    V2 { dist: usize, cpu: usize },
    V3 { dist: usize, redist: usize },
}

fn enable_timer_ppi(base: usize) {
    mmio_w(base + 0x100, 1 << TIMER_PPI); // ISENABLER0
    let w = base + 0x400 + (TIMER_PPI as usize / 4) * 4;
    let sh = (TIMER_PPI % 4) * 8;
    mmio_w(w, (mmio_r(w) & !(0xff << sh)) | (0x80 << sh));
}

impl Gic {
    /// Distributor setup, once, on the boot CPU.
    pub fn init_global(&self) {
        match *self {
            Gic::V2 { dist, .. } => mmio_w(dist, 1),
            Gic::V3 { dist, .. } => {
                mmio_w(dist, (1 << 4) | (1 << 1)); // affinity routing, group 1
                while mmio_r(dist) & (1 << 31) != 0 {}
            }
        }
    }

    /// Per-CPU setup, run on each CPU.
    pub fn init_cpu(&self) -> Result<(), &'static str> {
        match *self {
            Gic::V2 { dist, cpu } => {
                enable_timer_ppi(dist); // banked per CPU
                mmio_w(cpu + 0x04, 0xff);
                mmio_w(cpu, 1);
            }
            Gic::V3 { redist, .. } => {
                let want = crate::arch::affinity();
                let mut r = redist;
                loop {
                    let aff = mmio_r(r + 0x0c);
                    if aff == want {
                        break;
                    }
                    if mmio_r(r + 0x08) & (1 << 4) != 0 {
                        return Err("no redistributor for this CPU");
                    }
                    r += 0x2_0000;
                }
                mmio_w(r + 0x14, mmio_r(r + 0x14) & !(1 << 1)); // WAKER.ProcessorSleep
                while mmio_r(r + 0x14) & (1 << 2) != 0 {}
                let sgi = r + 0x1_0000;
                mmio_w(sgi + 0x80, !0); // IGROUPR0: group 1
                enable_timer_ppi(sgi);
                crate::arch::gic3_cpu_init()?;
            }
        }
        Ok(())
    }

    pub fn ack(&self) -> u32 {
        match *self {
            Gic::V2 { cpu, .. } => mmio_r(cpu + 0x0c) & 0x3ff,
            Gic::V3 { .. } => crate::arch::gic3_ack(),
        }
    }
    pub fn eoi(&self, id: u32) {
        match *self {
            Gic::V2 { cpu, .. } => mmio_w(cpu + 0x10, id),
            Gic::V3 { .. } => crate::arch::gic3_eoi(id),
        }
    }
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
    pub fn probe(base: u64, page: u64) -> Option<VirtioBlk> {
        let b = base as usize;
        if mmio_r(b) != 0x7472_6976 || mmio_r(b + 8) != 2 {
            return None;
        }
        if mmio_r(b + 4) != 2 {
            kprintln!("virtio: legacy block device ignored (need virtio-mmio version 2)");
            return None;
        }
        let status = |v: u32| mmio_w(b + 0x70, v);
        status(0);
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
