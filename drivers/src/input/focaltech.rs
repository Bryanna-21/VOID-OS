//! FocalTech FT5x06 / FT6x36 touch controllers over I2C.
use super::event::Contact;
use crate::bus::i2c::I2c;
use crate::{Error, Result};
use alloc::vec::Vec;

pub const ADDRESS: u8 = 0x38;
const TOUCHES: u8 = 0x02;
const CHIP_ID: u8 = 0xa3;
const POINT_SIZE: usize = 6;
const MAX_POINTS: usize = 5;
const EVENT_UP: u8 = 1;
const EVENT_RESERVED: u8 = 3;

pub struct Focaltech<B> {
    pub bus: B,
    pub chip: u8,
}

impl<B: I2c> Focaltech<B> {
    pub fn probe(mut bus: B) -> Result<Self> {
        let mut chip = [0];
        match bus.write_read(ADDRESS, &[CHIP_ID], &mut chip) {
            Err(Error::Nack) => return Err(Error::Absent),
            other => other?,
        }
        Ok(Focaltech { bus, chip: chip[0] })
    }

    /// The fingers now on the panel.
    pub fn poll(&mut self) -> Result<Vec<Contact>> {
        // The count and the points in one read, so that they belong together.
        let mut data = [0; 1 + POINT_SIZE * MAX_POINTS];
        self.bus.write_read(ADDRESS, &[TOUCHES], &mut data)?;
        let count = usize::from(data[0] & 0x0f);
        if count > MAX_POINTS {
            return Err(Error::Protocol);
        }
        Ok(data[1..]
            .chunks_exact(POINT_SIZE)
            .take(count)
            .filter(|p| !matches!(p[0] >> 6, EVENT_UP | EVENT_RESERVED))
            .map(|p| Contact {
                id: p[2] >> 4,
                x: u16::from_be_bytes([p[0] & 0x0f, p[1]]),
                y: u16::from_be_bytes([p[2] & 0x0f, p[3]]),
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bus::i2c::FakeI2c;

    #[test]
    fn reads_points_and_drops_lifted_fingers() {
        let mut chip = FakeI2c::new(ADDRESS, 1);
        chip.set(u16::from(CHIP_ID), &[0x64]);
        let mut f = Focaltech::probe(chip).unwrap();
        assert_eq!(f.chip, 0x64);
        assert!(f.poll().unwrap().is_empty());
        f.bus.set(
            u16::from(TOUCHES),
            &[2, 0x81, 0x2c, 0x12, 0x58, 0, 0, 0x40, 1, 0, 1, 0, 0],
        );
        assert_eq!(
            f.poll().unwrap(),
            [Contact {
                id: 1,
                x: 300,
                y: 600
            }]
        );
        f.bus.set(u16::from(TOUCHES), &[9]);
        assert_eq!(f.poll(), Err(Error::Protocol));
        assert!(matches!(
            Focaltech::probe(FakeI2c::new(0x5d, 1)),
            Err(Error::Absent)
        ));
    }
}
