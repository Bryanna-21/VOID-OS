//! Goodix GT9xx touch controllers over I2C (16-bit register addresses).
use super::event::Contact;
use crate::bus::i2c::I2c;
use crate::{Error, Result};
use alloc::vec::Vec;

/// The two addresses the chip can be strapped to.
pub const ADDRESSES: [u8; 2] = [0x5d, 0x14];
const PRODUCT_ID: u16 = 0x8140;
const CONFIG: u16 = 0x8047;
const STATUS: u16 = 0x814e;
const POINT_SIZE: usize = 8;
const MAX_POINTS: usize = 10;

pub struct Goodix<B> {
    pub bus: B,
    address: u8,
    /// Panel size from the chip's configuration.
    pub size: (u16, u16),
}

impl<B: I2c> Goodix<B> {
    pub fn probe(mut bus: B) -> Result<Self> {
        for address in ADDRESSES {
            let mut id = [0; 4];
            match bus.write_read(address, &PRODUCT_ID.to_be_bytes(), &mut id) {
                Err(Error::Nack) => continue,
                Err(e) => return Err(e),
                Ok(()) => {}
            }
            if !id[0].is_ascii_digit() {
                return Err(Error::Protocol);
            }
            // Byte 0 is the configuration version; the size follows.
            let mut config = [0; 5];
            bus.write_read(address, &CONFIG.to_be_bytes(), &mut config)?;
            let size = (
                u16::from_le_bytes([config[1], config[2]]),
                u16::from_le_bytes([config[3], config[4]]),
            );
            if size.0 == 0 || size.1 == 0 {
                return Err(Error::Protocol);
            }
            return Ok(Goodix { bus, address, size });
        }
        Err(Error::Absent)
    }

    /// The fingers now on the panel, or `None` if there is no new report.
    pub fn poll(&mut self) -> Result<Option<Vec<Contact>>> {
        let mut status = [0];
        self.bus
            .write_read(self.address, &STATUS.to_be_bytes(), &mut status)?;
        if status[0] & 0x80 == 0 {
            return Ok(None);
        }
        let count = usize::from(status[0] & 0x0f);
        let result = if count > MAX_POINTS {
            Err(Error::Protocol)
        } else {
            let mut points = [0; POINT_SIZE * MAX_POINTS];
            let points = &mut points[..count * POINT_SIZE];
            if count > 0 {
                self.bus
                    .write_read(self.address, &(STATUS + 1).to_be_bytes(), points)?;
            }
            Ok(Some(
                points
                    .chunks_exact(POINT_SIZE)
                    .map(|p| Contact {
                        id: p[0] & 0x0f,
                        x: u16::from_le_bytes([p[1], p[2]]),
                        y: u16::from_le_bytes([p[3], p[4]]),
                    })
                    .collect(),
            ))
        };
        // The chip holds the next report back until the status is cleared.
        let [high, low] = STATUS.to_be_bytes();
        self.bus.write(self.address, &[high, low, 0])?;
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bus::i2c::FakeI2c;

    #[test]
    fn reads_reports_and_clears_them() {
        let mut chip = FakeI2c::new(0x14, 2);
        chip.set(PRODUCT_ID, b"911\0");
        chip.set(CONFIG, &[0x41, 0xd0, 0x02, 0x00, 0x05]);
        let mut g = Goodix::probe(chip).unwrap();
        assert_eq!(g.size, (720, 1280));
        assert_eq!(g.poll(), Ok(None));
        g.bus.set(STATUS, &[0x82]);
        g.bus.set(
            STATUS + 1,
            &[0, 10, 0, 20, 0, 5, 0, 0, 1, 0x2c, 1, 0x58, 2, 9, 0, 0],
        );
        assert_eq!(
            g.poll().unwrap().unwrap(),
            [
                Contact {
                    id: 0,
                    x: 10,
                    y: 20
                },
                Contact {
                    id: 1,
                    x: 300,
                    y: 600
                }
            ]
        );
        assert_eq!(g.bus.writes, [(STATUS, vec![0])]);
        assert_eq!(g.poll(), Ok(None), "cleared");
        g.bus.set(STATUS, &[0x8f]);
        assert_eq!(g.poll(), Err(Error::Protocol));
        assert!(matches!(
            Goodix::probe(FakeI2c::new(0x38, 2)),
            Err(Error::Absent)
        ));
    }
}
