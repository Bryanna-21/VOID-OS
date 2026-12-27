//! SPI: the interface and a master made from GPIO pins.
use crate::{Delay, Result};

pub trait Spi {
    /// Send `data` while receiving the same number of bytes into it.
    fn transfer(&mut self, data: &mut [u8]) -> Result<()>;
}

pub trait SpiPins {
    fn set_clock(&mut self, high: bool);
    fn set_out(&mut self, high: bool);
    fn input(&mut self) -> bool;
    /// Chip select, active low.
    fn set_select(&mut self, selected: bool);
}

/// Clock polarity and phase, the usual modes 0 to 3.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mode {
    pub idle_high: bool,
    pub sample_on_second_edge: bool,
}

impl Mode {
    pub const fn number(n: u8) -> Mode {
        Mode {
            idle_high: n & 2 != 0,
            sample_on_second_edge: n & 1 != 0,
        }
    }
}

pub struct BitBang<P, D> {
    pub pins: P,
    delay: D,
    mode: Mode,
    half_us: u32,
}

impl<P: SpiPins, D: Delay> BitBang<P, D> {
    pub fn new(mut pins: P, delay: D, mode: Mode, half_us: u32) -> Self {
        pins.set_select(false);
        pins.set_clock(mode.idle_high);
        BitBang {
            pins,
            delay,
            mode,
            half_us,
        }
    }

    fn edge(&mut self, leading: bool) {
        self.delay.delay_us(self.half_us);
        self.pins.set_clock(self.mode.idle_high != leading);
    }
}

impl<P: SpiPins, D: Delay> Spi for BitBang<P, D> {
    fn transfer(&mut self, data: &mut [u8]) -> Result<()> {
        self.pins.set_select(true);
        for byte in data {
            let mut received = 0;
            for i in (0..8).rev() {
                let out = *byte >> i & 1 != 0;
                if self.mode.sample_on_second_edge {
                    self.edge(true);
                    self.pins.set_out(out);
                    self.edge(false);
                    received = received << 1 | u8::from(self.pins.input());
                } else {
                    self.pins.set_out(out);
                    self.edge(true);
                    received = received << 1 | u8::from(self.pins.input());
                    self.edge(false);
                }
            }
            *byte = received;
        }
        self.pins.set_select(false);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::NoDelay;

    /// A device that answers with the inverse of each bit, sampled on the mode's edge.
    struct Inverter {
        mode: Mode,
        clock: bool,
        out: bool,
        answer: bool,
        seen: Vec<bool>,
        selected: bool,
    }

    impl SpiPins for Inverter {
        fn set_clock(&mut self, high: bool) {
            if high == self.clock {
                return;
            }
            self.clock = high;
            let leading = high != self.mode.idle_high;
            if self.selected && leading != self.mode.sample_on_second_edge {
                self.seen.push(self.out);
                self.answer = !self.out;
            }
        }
        fn set_out(&mut self, high: bool) {
            self.out = high;
        }
        fn input(&mut self) -> bool {
            self.answer
        }
        fn set_select(&mut self, selected: bool) {
            self.selected = selected;
        }
    }

    #[test]
    fn all_four_modes() {
        for n in 0..4 {
            let mode = Mode::number(n);
            let device = Inverter {
                mode,
                clock: mode.idle_high,
                out: false,
                answer: false,
                seen: Vec::new(),
                selected: false,
            };
            let mut spi = BitBang::new(device, NoDelay, mode, 1);
            let mut data = [0xb4, 0x01];
            spi.transfer(&mut data).unwrap();
            assert_eq!(data, [!0xb4, !0x01], "mode {n}");
            assert_eq!(spi.pins.seen.len(), 16, "mode {n}");
            assert!(!spi.pins.selected);
            assert_eq!(spi.pins.clock, mode.idle_high);
        }
    }
}
