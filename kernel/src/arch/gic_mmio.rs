//! Memory-mapped registers of the GICv2 and GICv3 interrupt controllers.
use super::TIMER_PPI;

fn mmio_r(a: usize) -> u32 {
    // SAFETY: callers pass registers inside the Device-mapped MMIO window.
    unsafe { core::ptr::read_volatile(a as *const u32) }
}
fn mmio_w(a: usize, v: u32) {
    // SAFETY: callers pass registers inside the Device-mapped MMIO window.
    unsafe { core::ptr::write_volatile(a as *mut u32, v) }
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
                let want = super::affinity();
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
                super::gic3_cpu_init()?;
            }
        }
        Ok(())
    }

    pub fn ack(&self) -> u32 {
        match *self {
            Gic::V2 { cpu, .. } => mmio_r(cpu + 0x0c) & 0x3ff,
            Gic::V3 { .. } => super::gic3_ack(),
        }
    }
    pub fn eoi(&self, id: u32) {
        match *self {
            Gic::V2 { cpu, .. } => mmio_w(cpu + 0x10, id),
            Gic::V3 { .. } => super::gic3_eoi(id),
        }
    }
}
