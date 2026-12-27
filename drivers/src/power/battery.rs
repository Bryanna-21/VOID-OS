//! Maxim MAX17040 and MAX17048 fuel gauges over I2C.
use crate::bus::i2c::I2c;
use crate::{Error, Result};

pub const ADDRESS: u8 = 0x36;
const VCELL: u8 = 0x02;
const SOC: u8 = 0x04;
const VERSION: u8 = 0x08;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Model {
    Max17040,
    Max17048,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Status {
    pub millivolts: u32,
    /// Charge, 0 to 100.
    pub percent: u8,
}

pub struct Gauge<B> {
    pub bus: B,
    model: Model,
}

impl<B: I2c> Gauge<B> {
    /// The two chips cannot be told apart reliably, so the board says which it has.
    pub fn probe(bus: B, model: Model) -> Result<Self> {
        let mut gauge = Gauge { bus, model };
        match gauge.read(VERSION) {
            Err(Error::Nack) => Err(Error::Absent),
            Err(e) => Err(e),
            Ok(0 | 0xffff) => Err(Error::Protocol),
            Ok(_) => Ok(gauge),
        }
    }

    fn read(&mut self, register: u8) -> Result<u16> {
        let mut b = [0; 2];
        self.bus.write_read(ADDRESS, &[register], &mut b)?;
        Ok(u16::from_be_bytes(b))
    }

    pub fn status(&mut self) -> Result<Status> {
        let raw = u32::from(self.read(VCELL)?);
        let microvolts = match self.model {
            // 1.25 mV per step in the upper 12 bits.
            Model::Max17040 => (raw >> 4) * 1250,
            // 78.125 µV per step.
            Model::Max17048 => raw * 625 / 8,
        };
        // The upper byte is whole percent; it can read slightly over 100.
        let percent = (self.read(SOC)? >> 8).min(100) as u8;
        Ok(Status {
            millivolts: microvolts / 1000,
            percent,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bus::i2c::FakeI2c;

    /// Registers are 16 bits wide, two byte addresses apart.
    fn chip(vcell: u16, soc: u16) -> FakeI2c {
        let mut c = FakeI2c::new(ADDRESS, 1);
        c.set(VERSION.into(), &[0, 0x12]);
        c.set(VCELL.into(), &vcell.to_be_bytes());
        c.set(SOC.into(), &soc.to_be_bytes());
        c
    }

    #[test]
    fn voltage_and_charge() {
        let mut g = Gauge::probe(chip(0xc000, 0x5580), Model::Max17048).unwrap();
        assert_eq!(
            g.status(),
            Ok(Status {
                millivolts: 3840,
                percent: 85
            })
        );
        let mut g = Gauge::probe(chip(0xc000, 0x6600), Model::Max17040).unwrap();
        assert_eq!(
            g.status(),
            Ok(Status {
                millivolts: 3840,
                percent: 100
            })
        );
        assert!(matches!(
            Gauge::probe(FakeI2c::new(1, 1), Model::Max17040),
            Err(Error::Absent)
        ));
    }
}
