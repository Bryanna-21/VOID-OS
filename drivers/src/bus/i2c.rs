//! I2C: the interface touch, battery and power drivers use, and a master made from two
//! GPIO pins.
use crate::{Delay, Error, Result};

pub trait I2c {
    /// Write `data` to the 7-bit `address`, then, if `out` is not empty, read into it
    /// after a repeated start.
    fn write_read(&mut self, address: u8, data: &[u8], out: &mut [u8]) -> Result<()>;

    fn write(&mut self, address: u8, data: &[u8]) -> Result<()> {
        self.write_read(address, data, &mut [])
    }
}

impl<T: I2c + ?Sized> I2c for &mut T {
    fn write_read(&mut self, address: u8, data: &[u8], out: &mut [u8]) -> Result<()> {
        (**self).write_read(address, data, out)
    }
}

/// Two open-drain pins: `true` releases a line (it is pulled high), `false` drives it low.
pub trait I2cPins {
    fn set_scl(&mut self, high: bool);
    fn set_sda(&mut self, high: bool);
    fn scl(&mut self) -> bool;
    fn sda(&mut self) -> bool;
}

pub struct BitBang<P, D> {
    pub pins: P,
    delay: D,
    /// Half of a clock period: 5 µs gives about 100 kHz.
    half_us: u32,
}

impl<P: I2cPins, D: Delay> BitBang<P, D> {
    pub fn new(pins: P, delay: D, half_us: u32) -> Self {
        BitBang {
            pins,
            delay,
            half_us,
        }
    }

    fn pause(&mut self) {
        self.delay.delay_us(self.half_us);
    }

    /// Release the clock and wait while the device holds it low (clock stretching).
    fn clock_high(&mut self) -> Result<()> {
        self.pins.set_scl(true);
        for _ in 0..1000 {
            if self.pins.scl() {
                self.pause();
                return Ok(());
            }
            self.delay.delay_us(10);
        }
        Err(Error::Timeout)
    }

    fn clock_low(&mut self) {
        self.pins.set_scl(false);
        self.pause();
    }

    fn start(&mut self) -> Result<()> {
        self.pins.set_sda(true);
        self.pause();
        self.clock_high()?;
        self.pins.set_sda(false);
        self.pause();
        self.clock_low();
        Ok(())
    }

    fn stop(&mut self) -> Result<()> {
        self.pins.set_sda(false);
        self.pause();
        self.clock_high()?;
        self.pins.set_sda(true);
        self.pause();
        Ok(())
    }

    fn bit(&mut self, out: bool) -> Result<bool> {
        self.pins.set_sda(out);
        self.pause();
        self.clock_high()?;
        let value = self.pins.sda();
        self.clock_low();
        Ok(value)
    }

    fn send(&mut self, byte: u8) -> Result<()> {
        for i in (0..8).rev() {
            self.bit(byte >> i & 1 != 0)?;
        }
        // The device acknowledges by holding the data line low.
        if self.bit(true)? {
            return Err(Error::Nack);
        }
        Ok(())
    }

    fn receive(&mut self, more: bool) -> Result<u8> {
        let mut byte = 0;
        for _ in 0..8 {
            byte = byte << 1 | u8::from(self.bit(true)?);
        }
        self.bit(!more)?;
        Ok(byte)
    }

    fn transfer(&mut self, address: u8, data: &[u8], out: &mut [u8]) -> Result<()> {
        if !data.is_empty() || out.is_empty() {
            self.start()?;
            self.send(address << 1)?;
            for &b in data {
                self.send(b)?;
            }
        }
        if !out.is_empty() {
            self.start()?;
            self.send(address << 1 | 1)?;
            let last = out.len() - 1;
            for (i, b) in out.iter_mut().enumerate() {
                *b = self.receive(i != last)?;
            }
        }
        Ok(())
    }
}

impl<P: I2cPins, D: Delay> I2c for BitBang<P, D> {
    fn write_read(&mut self, address: u8, data: &[u8], out: &mut [u8]) -> Result<()> {
        if address > 0x7f {
            return Err(Error::Invalid);
        }
        let result = self.transfer(address, data, out);
        // The bus must be released whatever happened.
        let stopped = self.stop();
        result.and(stopped)
    }
}

/// A register-file device for tests: the first byte written selects a register
/// (`width` bytes, big endian), further bytes are stored from there.
#[cfg(test)]
pub(crate) struct FakeI2c {
    pub address: u8,
    pub width: usize,
    pub registers: std::collections::BTreeMap<u16, u8>,
    pub writes: Vec<(u16, Vec<u8>)>,
}

#[cfg(test)]
impl FakeI2c {
    pub fn new(address: u8, width: usize) -> Self {
        FakeI2c {
            address,
            width,
            registers: Default::default(),
            writes: Vec::new(),
        }
    }
    pub fn set(&mut self, at: u16, bytes: &[u8]) {
        for (i, &b) in bytes.iter().enumerate() {
            self.registers.insert(at + i as u16, b);
        }
    }
}

#[cfg(test)]
impl I2c for FakeI2c {
    fn write_read(&mut self, address: u8, data: &[u8], out: &mut [u8]) -> Result<()> {
        if address != self.address {
            return Err(Error::Nack);
        }
        let (at, rest) = data.split_at(self.width);
        let at = at.iter().fold(0u16, |v, &b| v << 8 | u16::from(b));
        if !rest.is_empty() {
            self.writes.push((at, rest.to_vec()));
            self.set(at, rest);
        }
        for (i, b) in out.iter_mut().enumerate() {
            *b = *self.registers.get(&(at + i as u16)).unwrap_or(&0);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::NoDelay;

    /// A device that follows the wires, edge by edge.
    #[derive(Default)]
    struct Wire {
        master_scl: bool,
        master_sda: bool,
        slave_low: bool,
        bits: u32,
        shift: u8,
        received: Vec<u8>,
        reply: Vec<u8>,
        reading: bool,
        addressed: bool,
        first: bool,
        out_index: usize,
        stops: usize,
    }

    impl Wire {
        const ADDRESS: u8 = 0x2a;
        fn line(&self) -> bool {
            self.master_sda && !self.slave_low
        }
        fn rising(&mut self) {
            if self.bits < 8 {
                self.shift = self.shift << 1 | u8::from(self.line());
            }
            self.bits += 1;
        }
        fn falling(&mut self) {
            if self.bits == 8 {
                if self.first {
                    self.addressed = self.shift >> 1 == Self::ADDRESS;
                    self.slave_low = self.addressed;
                } else if self.reading {
                    self.slave_low = false; // the master acknowledges
                } else if self.addressed {
                    self.received.push(self.shift);
                    self.slave_low = true;
                }
            } else if self.bits == 9 {
                self.slave_low = false;
                if self.first {
                    self.reading = self.addressed && self.shift & 1 != 0;
                    self.first = false;
                } else if self.reading {
                    self.out_index += 1;
                }
                self.bits = 0;
            }
            if self.reading && self.bits < 8 {
                let byte = self.reply.get(self.out_index).copied().unwrap_or(0xff);
                self.slave_low = byte & (0x80 >> self.bits) == 0;
            }
        }
    }

    impl I2cPins for Wire {
        fn set_scl(&mut self, high: bool) {
            let was = self.master_scl;
            self.master_scl = high;
            match (was, high) {
                (false, true) => self.rising(),
                (true, false) if !self.first || self.bits > 0 => self.falling(),
                _ => {}
            }
        }
        fn set_sda(&mut self, high: bool) {
            let was = self.line();
            self.master_sda = high;
            if self.master_scl && was != self.line() {
                if was {
                    // start
                    (self.bits, self.first, self.reading) = (0, true, false);
                } else {
                    self.stops += 1;
                    self.slave_low = false;
                }
            }
        }
        fn scl(&mut self) -> bool {
            self.master_scl
        }
        fn sda(&mut self) -> bool {
            self.line()
        }
    }

    #[test]
    fn bit_banged_transfers_reach_the_device() {
        let wire = Wire {
            master_scl: true,
            master_sda: true,
            reply: vec![0xa5, 0x3c],
            ..Wire::default()
        };
        let mut bus = BitBang::new(wire, NoDelay, 5);
        let mut out = [0; 2];
        bus.write_read(Wire::ADDRESS, &[0x10, 0x81], &mut out)
            .unwrap();
        assert_eq!(bus.pins.received, [0x10, 0x81]);
        assert_eq!(out, [0xa5, 0x3c]);
        assert_eq!(bus.pins.stops, 1);
        assert_eq!(bus.write(0x33, &[1]), Err(Error::Nack));
        assert_eq!(bus.pins.stops, 2, "the bus is released after a failure");
        assert_eq!(bus.write(0x80, &[]), Err(Error::Invalid));
    }
}
