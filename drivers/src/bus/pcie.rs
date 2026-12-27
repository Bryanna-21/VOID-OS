//! PCI Express through ECAM: find the devices, give their memory regions addresses and
//! switch them on. There is no firmware to have done this already.
use crate::{Mmio, Registers};
use alloc::vec::Vec;

/// Bus, device and function.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Function {
    pub bus: u8,
    pub device: u8,
    pub function: u8,
}

pub trait ConfigSpace {
    /// `offset` is a multiple of 4. An absent function reads as all ones.
    fn read(&mut self, f: Function, offset: u16) -> u32;
    fn write(&mut self, f: Function, offset: u16, value: u32);
    /// Number of buses that can be addressed.
    fn buses(&self) -> u16;
}

/// Configuration space mapped in memory: 4 KiB per function, 1 MiB per bus.
pub struct Ecam {
    regs: Mmio,
    buses: u16,
}

impl Ecam {
    /// # Safety
    /// `regs` must cover `buses` MiB of ECAM.
    pub unsafe fn new(regs: Mmio, buses: u16) -> Self {
        Ecam {
            regs,
            buses: buses.min(256),
        }
    }
    fn at(&self, f: Function, offset: u16) -> Option<usize> {
        (u16::from(f.bus) < self.buses && f.device < 32 && f.function < 8).then(|| {
            usize::from(f.bus) << 20
                | usize::from(f.device) << 15
                | usize::from(f.function) << 12
                | usize::from(offset & 0xffc)
        })
    }
}

impl ConfigSpace for Ecam {
    fn read(&mut self, f: Function, offset: u16) -> u32 {
        self.at(f, offset).map_or(!0, |a| self.regs.read32(a))
    }
    fn write(&mut self, f: Function, offset: u16, value: u32) {
        if let Some(a) = self.at(f, offset) {
            self.regs.write32(a, value);
        }
    }
    fn buses(&self) -> u16 {
        self.buses
    }
}

/// Addresses that device memory regions may be given.
pub struct Window {
    next: u64,
    end: u64,
}

impl Window {
    pub fn new(base: u64, size: u64) -> Self {
        Window {
            next: base,
            end: base.saturating_add(size),
        }
    }
    fn align(&mut self, to: u64) {
        self.next = self.next.checked_next_multiple_of(to).unwrap_or(self.end);
    }
    /// `size` is a power of two; the region is aligned to it.
    fn take(&mut self, size: u64) -> Option<u64> {
        let at = self.next.checked_next_multiple_of(size)?;
        let end = at.checked_add(size)?;
        (end <= self.end).then(|| {
            self.next = end;
            at
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bar {
    pub address: u64,
    pub size: u64,
}

#[derive(Debug)]
pub struct Device {
    pub at: Function,
    pub vendor: u16,
    pub id: u16,
    /// Base class, subclass and programming interface.
    pub class: u32,
    /// Memory regions that were given an address.
    pub bars: [Option<Bar>; 6],
}

const COMMAND: u16 = 0x04;
const MEMORY: u32 = 0x2;
const MASTER: u32 = 0x4;
const BAR0: u16 = 0x10;
const MIB: u64 = 1 << 20;

fn command(cfg: &mut impl ConfigSpace, f: Function, clear: u32, set: u32) {
    // The upper half is the status register, whose bits are cleared by writing ones.
    let value = cfg.read(f, COMMAND) & 0xffff;
    cfg.write(f, COMMAND, value & !clear | set);
}

/// Size each memory BAR and give it an address. I/O regions are left alone.
fn place(
    cfg: &mut impl ConfigSpace,
    f: Function,
    count: usize,
    window: &mut Window,
) -> [Option<Bar>; 6] {
    let mut bars = [None; 6];
    let mut i = 0;
    while i < count {
        let reg = BAR0 + i as u16 * 4;
        cfg.write(f, reg, !0);
        let low = cfg.read(f, reg);
        let wide = low & 0x7 == 0x4 && i + 1 < count;
        let step = if wide { 2 } else { 1 };
        if low & 1 != 0 || low == 0 {
            cfg.write(f, reg, 0);
            i += step;
            continue;
        }
        let high = if wide {
            cfg.write(f, reg + 4, !0);
            cfg.read(f, reg + 4)
        } else {
            !0
        };
        let mask = u64::from(high) << 32 | u64::from(low & !0xf);
        let size = (!mask).wrapping_add(1);
        let address = size
            .is_power_of_two()
            .then(|| window.take(size.max(4096)))
            .flatten();
        cfg.write(f, reg, address.unwrap_or(0) as u32);
        if wide {
            cfg.write(f, reg + 4, (address.unwrap_or(0) >> 32) as u32);
        }
        bars[i] = address.map(|address| Bar { address, size });
        i += step;
    }
    bars
}

fn scan(
    cfg: &mut impl ConfigSpace,
    bus: u8,
    next_bus: &mut u16,
    window: &mut Window,
    found: &mut Vec<Device>,
) {
    for device in 0..32 {
        let first = Function {
            bus,
            device,
            function: 0,
        };
        if cfg.read(first, 0) & 0xffff == 0xffff {
            continue;
        }
        let many = cfg.read(first, 0x0c) >> 16 & 0x80 != 0;
        for function in 0..if many { 8 } else { 1 } {
            let f = Function { function, ..first };
            let id = cfg.read(f, 0);
            if id & 0xffff == 0xffff {
                continue;
            }
            let class = cfg.read(f, 0x08) >> 8;
            let header = cfg.read(f, 0x0c) >> 16 & 0x7f;
            // No decoding while the addresses are changed.
            command(cfg, f, MEMORY | MASTER, 0);
            let bars = place(cfg, f, if header == 0 { 6 } else { 2 }, window);
            if header == 1 {
                if *next_bus >= cfg.buses() {
                    continue;
                }
                let secondary = *next_bus as u8;
                *next_bus += 1;
                let numbers =
                    |last: u8| u32::from(bus) | u32::from(secondary) << 8 | u32::from(last) << 16;
                cfg.write(f, 0x18, numbers(0xff));
                // A bridge forwards memory in whole MiB.
                window.align(MIB);
                let base = window.next;
                scan(cfg, secondary, next_bus, window, found);
                window.align(MIB);
                cfg.write(f, 0x18, numbers((*next_bus - 1) as u8));
                let range = if window.next > base {
                    let limit = window.next - 1;
                    (base >> 16) as u32 & 0xfff0 | (limit as u32 & 0xfff0_0000)
                } else {
                    0x0000_fff0 // base above limit: closed
                };
                cfg.write(f, 0x20, range);
                cfg.write(f, 0x24, 0x0000_fff0);
                cfg.write(f, 0x28, 0);
                cfg.write(f, 0x2c, 0);
            } else if header != 0 {
                continue;
            }
            command(cfg, f, 0, MEMORY | MASTER);
            found.push(Device {
                at: f,
                vendor: id as u16,
                id: (id >> 16) as u16,
                class,
                bars,
            });
        }
    }
}

/// Every device reachable from bus 0, configured. The window must lie below 4 GiB for
/// devices behind bridges.
pub fn enumerate(cfg: &mut impl ConfigSpace, mut window: Window) -> Vec<Device> {
    let mut found = Vec::new();
    scan(cfg, 0, &mut 1, &mut window, &mut found);
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    /// Registers with the bits that software can change.
    #[derive(Default)]
    struct Fake(HashMap<(u8, u8, u16), (u32, u32)>);

    impl Fake {
        fn add(&mut self, parent: u8, device: u8, id: u32, class: u32, bridge: bool) {
            let r = |m: &mut HashMap<_, _>, o: u16, v: u32, w: u32| {
                m.insert((parent, device, o), (v, w));
            };
            r(&mut self.0, 0, id, 0);
            r(&mut self.0, 4, 0, 0xffff);
            r(&mut self.0, 8, class << 8, 0);
            r(&mut self.0, 0x0c, u32::from(bridge) << 16, 0);
            for o in [0x18, 0x20, 0x24, 0x28, 0x2c] {
                r(&mut self.0, o, 0, !0);
            }
        }
        fn bar(&mut self, parent: u8, device: u8, index: u16, flags: u32, size: u32) {
            self.0
                .insert((parent, device, 0x10 + index * 4), (flags, !(size - 1)));
            if flags & 0x7 == 4 {
                self.0.insert((parent, device, 0x14 + index * 4), (0, !0));
            }
        }
        fn get(&self, bus: u8, device: u8, offset: u16) -> u32 {
            self.0[&(bus, device, offset)].0
        }
    }

    impl ConfigSpace for Fake {
        fn read(&mut self, f: Function, o: u16) -> u32 {
            if f.function != 0 || !self.0.contains_key(&(f.bus, f.device, 0)) {
                return !0;
            }
            self.0.get(&(f.bus, f.device, o)).map_or(0, |r| r.0)
        }
        fn write(&mut self, f: Function, o: u16, v: u32) {
            if let Some(r) = self.0.get_mut(&(f.bus, f.device, o)) {
                r.0 = r.0 & !r.1 | v & r.1;
            }
        }
        fn buses(&self) -> u16 {
            16
        }
    }

    #[test]
    fn devices_behind_a_bridge_get_addresses_inside_its_window() {
        let mut c = Fake::default();
        c.add(0, 1, 0x0007_1b36, 0x080501, false);
        c.bar(0, 1, 0, 0, 256);
        c.add(0, 2, 0x0001_1b36, 0x060400, true);
        c.add(0, 3, 0x0010_1b36, 0x010802, false);
        c.bar(0, 3, 0, 4, 0x4000);
        c.add(1, 0, 0x0013_1b36, 0x010901, false);
        c.bar(1, 0, 0, 4, 0x1000);
        let found = enumerate(&mut c, Window::new(0x1000_0000, 0x1000_0000));
        assert_eq!(found.len(), 4);
        let by_class = |class| found.iter().find(|d| d.class == class).unwrap();
        let sd = by_class(0x080501).bars[0].unwrap();
        assert_eq!((sd.address, sd.size), (0x1000_0000, 256));
        let behind = by_class(0x010901);
        assert_eq!(behind.at.bus, 1);
        let b = behind.bars[0].unwrap();
        // The bridge's window: 1 MiB around the device behind it.
        assert_eq!(c.get(0, 2, 0x20), 0x1010_1010);
        assert_eq!(b.address, 0x1010_0000);
        assert_eq!(c.get(0, 2, 0x18), 0x0001_0100);
        let nvme = by_class(0x010802).bars[0].unwrap();
        assert!(nvme.address >= 0x1020_0000, "after the bridge window");
        assert_eq!(u64::from(c.get(0, 3, 0x10) & !0xf), nvme.address);
        assert_eq!(c.get(0, 1, 4), MEMORY | MASTER);
    }

    #[test]
    fn a_region_that_does_not_fit_is_not_given_an_address() {
        let mut c = Fake::default();
        c.add(0, 0, 0x0007_1b36, 0x080501, false);
        c.bar(0, 0, 0, 0, 0x10_0000);
        let found = enumerate(&mut c, Window::new(0x1000_0000, 0x1000));
        assert_eq!(found[0].bars[0], None);
    }
}
