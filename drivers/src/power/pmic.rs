//! X-Powers AXP209 power management chip: its adjustable supplies and power-off. Each
//! supply's safe range depends on what a board connects to it; the caller must know.
use crate::bus::i2c::I2c;
use crate::{Error, Result};

pub const ADDRESS: u8 = 0x34;
const OUTPUT_CONTROL: u8 = 0x12;
const OFF_CONTROL: u8 = 0x32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rail {
    Dcdc2,
    Dcdc3,
    Ldo2,
    Ldo3,
}

struct Info {
    enable_bit: u8,
    register: u8,
    shift: u8,
    mask: u8,
    min_mv: u32,
    max_mv: u32,
    step_mv: u32,
}

impl Rail {
    fn info(self) -> Info {
        let i = |enable_bit, register, shift, mask, min_mv, max_mv, step_mv| Info {
            enable_bit,
            register,
            shift,
            mask,
            min_mv,
            max_mv,
            step_mv,
        };
        match self {
            Rail::Dcdc2 => i(4, 0x23, 0, 0x3f, 700, 2275, 25),
            Rail::Dcdc3 => i(1, 0x27, 0, 0x7f, 700, 3500, 25),
            Rail::Ldo2 => i(2, 0x28, 4, 0x0f, 1800, 3300, 100),
            Rail::Ldo3 => i(6, 0x29, 0, 0x7f, 700, 3500, 25),
        }
    }
}

pub struct Axp209<B> {
    pub bus: B,
}

impl<B: I2c> Axp209<B> {
    fn read(&mut self, register: u8) -> Result<u8> {
        let mut b = [0];
        self.bus.write_read(ADDRESS, &[register], &mut b)?;
        Ok(b[0])
    }

    /// Change only the bits in `mask`.
    fn update(&mut self, register: u8, mask: u8, value: u8) -> Result<()> {
        let old = self.read(register)?;
        self.bus
            .write(ADDRESS, &[register, old & !mask | value & mask])
    }

    pub fn set_enabled(&mut self, rail: Rail, on: bool) -> Result<()> {
        let bit = 1 << rail.info().enable_bit;
        self.update(OUTPUT_CONTROL, bit, if on { bit } else { 0 })
    }

    /// Set a supply to exactly `mv`; values between steps are refused, not rounded.
    pub fn set_millivolts(&mut self, rail: Rail, mv: u32) -> Result<()> {
        let i = rail.info();
        if !(i.min_mv..=i.max_mv).contains(&mv) || !(mv - i.min_mv).is_multiple_of(i.step_mv) {
            return Err(Error::Invalid);
        }
        let code = ((mv - i.min_mv) / i.step_mv) as u8;
        self.update(i.register, i.mask << i.shift, code << i.shift)
    }

    pub fn millivolts(&mut self, rail: Rail) -> Result<u32> {
        let i = rail.info();
        let code = self.read(i.register)? >> i.shift & i.mask;
        Ok((i.min_mv + u32::from(code) * i.step_mv).min(i.max_mv))
    }

    pub fn power_off(&mut self) -> Result<()> {
        self.update(OFF_CONTROL, 0x80, 0x80)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bus::i2c::FakeI2c;

    #[test]
    fn supplies_are_changed_without_touching_their_neighbours() {
        let mut chip = FakeI2c::new(ADDRESS, 1);
        chip.set(0x28, &[0x05]);
        chip.set(u16::from(OUTPUT_CONTROL), &[0x41]);
        let mut p = Axp209 { bus: chip };
        p.set_millivolts(Rail::Ldo2, 3000).unwrap();
        assert_eq!(p.bus.registers[&0x28], 0xc5);
        assert_eq!(p.millivolts(Rail::Ldo2), Ok(3000));
        assert_eq!(p.set_millivolts(Rail::Ldo2, 3050), Err(Error::Invalid));
        assert_eq!(p.set_millivolts(Rail::Dcdc2, 2300), Err(Error::Invalid));
        p.set_enabled(Rail::Dcdc3, true).unwrap();
        assert_eq!(p.bus.registers[&0x12], 0x43);
        p.set_enabled(Rail::Ldo3, false).unwrap();
        assert_eq!(p.bus.registers[&0x12], 0x03);
        p.power_off().unwrap();
        assert_eq!(p.bus.registers[&0x32], 0x80);
    }
}
