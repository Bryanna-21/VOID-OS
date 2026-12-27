//! SD Host Controller Interface (the standard controller of the SD Association), moving
//! data through the data port, one block at a time. Drives SD cards and eMMC.
//!
//! Many phone chips have their own controllers instead; those need their own drivers.
use super::{BlockDevice, BlockError, SECTOR};
use crate::{Delay, Error, Registers, Result, wait_for};

const BLOCK_SIZE: usize = 0x04;
const BLOCK_COUNT: usize = 0x06;
const ARGUMENT: usize = 0x08;
const TRANSFER_MODE: usize = 0x0c;
const COMMAND: usize = 0x0e;
const RESPONSE: usize = 0x10;
const BUFFER: usize = 0x20;
const PRESENT: usize = 0x24;
const POWER: usize = 0x29;
const CLOCK: usize = 0x2c;
const TIMEOUT: usize = 0x2e;
const RESET: usize = 0x2f;
const STATUS: usize = 0x30;
const STATUS_ENABLE: usize = 0x34;
const SIGNAL_ENABLE: usize = 0x38;
const CAPABILITIES: usize = 0x40;
const VERSION: usize = 0xfe;

const INHIBIT_COMMAND: u32 = 1 << 0;
const INHIBIT_DATA: u32 = 1 << 1;
const CARD_PRESENT: u32 = 1 << 16;

const COMMAND_DONE: u32 = 1 << 0;
const TRANSFER_DONE: u32 = 1 << 1;
const WRITE_READY: u32 = 1 << 4;
const READ_READY: u32 = 1 << 5;
const ANY_ERROR: u32 = 1 << 15;
const COMMAND_TIMEOUT: u32 = 1 << 16;

/// Response formats as the command register wants them.
const NONE: u16 = 0x00;
const LONG: u16 = 0x09;
const UNCHECKED: u16 = 0x02;
const SHORT: u16 = 0x1a;
const BUSY: u16 = 0x1b;
const DATA: u16 = 0x20;

/// Error bits of a card status (R1) response.
const CARD_ERRORS: u32 = 0xfdf8_0000;
const SECOND: u32 = 1_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Sd,
    Mmc,
}

pub struct Sdhci<R, D> {
    regs: R,
    delay: D,
    pub kind: Kind,
    rca: u32,
    /// Commands take a block number rather than a byte address.
    block_addressed: bool,
    sectors: u64,
}

impl<R: Registers, D: Delay> Sdhci<R, D> {
    /// Reset the controller and bring up the card in its slot.
    pub fn new(regs: R, delay: D) -> Result<Self> {
        let mut host = Sdhci {
            regs,
            delay,
            kind: Kind::Sd,
            rca: 0,
            block_addressed: false,
            sectors: 0,
        };
        host.start()?;
        Ok(host)
    }

    fn reset(&mut self, lines: u8) -> Result<()> {
        self.regs.write8(RESET, lines);
        let regs = &mut self.regs;
        wait_for(&mut self.delay, SECOND / 10, || {
            Ok(regs.read8(RESET) & lines == 0)
        })
    }

    fn set_clock(&mut self, hz: u32) -> Result<()> {
        let version_3 = self.regs.read16(VERSION) & 0xff >= 2;
        let mut base = self.regs.read32(CAPABILITIES) >> 8 & 0xff;
        if base == 0 {
            base = 200; // unknown: assume fast, so that the card is not overclocked
        }
        // The clock is base / (2 * divisor), or base when the divisor is 0.
        let mut divisor = (base * 1_000_000).div_ceil(hz * 2);
        divisor = if version_3 {
            divisor.min(0x3ff)
        } else {
            divisor.next_power_of_two().min(0x80)
        };
        self.regs.write16(CLOCK, 0);
        let value = ((divisor & 0xff) << 8 | (divisor >> 8 & 3) << 6) as u16 | 1;
        self.regs.write16(CLOCK, value);
        let regs = &mut self.regs;
        wait_for(&mut self.delay, SECOND / 10, || {
            Ok(regs.read16(CLOCK) & 2 != 0)
        })?;
        self.regs.write16(CLOCK, value | 4);
        Ok(())
    }

    /// Wait for `bit` of the interrupt status and clear it.
    fn event(&mut self, bit: u32) -> Result<()> {
        let regs = &mut self.regs;
        let waited = wait_for(&mut self.delay, SECOND, || {
            let status = regs.read32(STATUS);
            if status & ANY_ERROR != 0 {
                regs.write32(STATUS, status);
                return Err(if status & COMMAND_TIMEOUT != 0 {
                    Error::Timeout
                } else {
                    Error::Device(status >> 16)
                });
            }
            Ok(status & bit != 0)
        });
        match waited {
            Ok(()) => self.regs.write32(STATUS, bit),
            // Leave the command and data machinery usable.
            Err(_) => self.reset(0x06)?,
        }
        waited
    }

    fn idle(&mut self, bits: u32) -> Result<()> {
        let regs = &mut self.regs;
        wait_for(&mut self.delay, SECOND, || {
            Ok(regs.read32(PRESENT) & bits == 0)
        })
    }

    fn command(&mut self, index: u16, argument: u32, format: u16) -> Result<[u32; 4]> {
        let uses_data = format & DATA != 0 || format == BUSY;
        self.idle(if uses_data {
            INHIBIT_COMMAND | INHIBIT_DATA
        } else {
            INHIBIT_COMMAND
        })?;
        self.regs.write32(STATUS, !0);
        self.regs.write32(ARGUMENT, argument);
        self.regs.write16(COMMAND, index << 8 | format);
        self.event(COMMAND_DONE)?;
        let mut response = [0; 4];
        for (i, r) in response.iter_mut().enumerate() {
            *r = self.regs.read32(RESPONSE + i * 4);
        }
        if format == BUSY {
            self.idle(INHIBIT_DATA)?;
            self.regs.write32(STATUS, TRANSFER_DONE);
        }
        Ok(response)
    }

    fn start(&mut self) -> Result<()> {
        self.reset(0x01)?;
        self.regs.write32(STATUS_ENABLE, 0xffff_0033);
        self.regs.write32(SIGNAL_ENABLE, 0); // polled
        let regs = &mut self.regs;
        wait_for(&mut self.delay, SECOND / 10, || {
            Ok(regs.read32(PRESENT) & CARD_PRESENT != 0)
        })
        .map_err(|_| Error::Absent)?;

        let supported = self.regs.read32(CAPABILITIES);
        let voltage = if supported & 1 << 24 != 0 {
            0x0e // 3.3 V
        } else if supported & 1 << 25 != 0 {
            0x0c // 3.0 V
        } else {
            0x0a // 1.8 V
        };
        self.regs.write8(POWER, voltage);
        self.regs.write8(POWER, voltage | 1);
        self.regs.write8(TIMEOUT, 0x0e);
        self.set_clock(400_000)?;
        self.delay.delay_us(1000);

        self.command(0, 0, NONE)?;
        // Cards of version 2 and later echo this pattern.
        let modern = match self.command(8, 0x1aa, SHORT) {
            Ok(r) if r[0] & 0xfff == 0x1aa => true,
            Ok(_) => return Err(Error::Protocol),
            Err(Error::Timeout) => false,
            Err(e) => return Err(e),
        };
        let ocr = match self.sd_ready(modern) {
            Ok(ocr) => ocr,
            // No answer to the SD commands: perhaps it is (e)MMC.
            Err(Error::Timeout) => {
                self.kind = Kind::Mmc;
                self.mmc_ready()?
            }
            Err(e) => return Err(e),
        };
        self.block_addressed = ocr & 1 << 30 != 0;

        self.command(2, 0, LONG)?; // identify
        if self.kind == Kind::Sd {
            self.rca = self.command(3, 0, SHORT)?[0] >> 16;
        } else {
            self.rca = 1;
            self.command(3, self.rca << 16, SHORT)?;
        }
        let csd = self.command(9, self.rca << 16, LONG)?;
        self.command(7, self.rca << 16, BUSY)?; // select
        self.sectors = capacity(&csd);
        if self.kind == Kind::Mmc && self.block_addressed {
            // Large eMMC states its size in the extended register block.
            let mut extended = [0u8; SECTOR];
            self.read_data(8, 0, &mut extended)?;
            let count =
                u32::from_le_bytes([extended[212], extended[213], extended[214], extended[215]]);
            if count != 0 {
                self.sectors = u64::from(count);
            }
        }
        if !self.block_addressed {
            self.command(16, SECTOR as u32, SHORT)?;
        }
        self.set_clock(25_000_000)
    }

    fn sd_ready(&mut self, modern: bool) -> Result<u32> {
        let argument = 0x00ff_8000 | u32::from(modern) << 30;
        for _ in 0..100 {
            self.command(55, 0, SHORT)?;
            let ocr = self.command(41, argument, UNCHECKED)?[0];
            if ocr & 1 << 31 != 0 {
                return Ok(ocr);
            }
            self.delay.delay_us(10_000);
        }
        Err(Error::Device(0))
    }

    fn mmc_ready(&mut self) -> Result<u32> {
        self.command(0, 0, NONE)?;
        for _ in 0..100 {
            let ocr = self.command(1, 0x40ff_8000, UNCHECKED)?[0];
            if ocr & 1 << 31 != 0 {
                return Ok(ocr);
            }
            self.delay.delay_us(10_000);
        }
        Err(Error::Device(0))
    }

    fn read_data(&mut self, index: u16, argument: u32, data: &mut [u8; SECTOR]) -> Result<()> {
        self.idle(INHIBIT_COMMAND | INHIBIT_DATA)?;
        self.regs.write16(BLOCK_SIZE, SECTOR as u16);
        self.regs.write16(BLOCK_COUNT, 1);
        self.regs.write16(TRANSFER_MODE, 0x10); // card to host
        let status = self.command(index, argument, SHORT | DATA)?[0];
        if status & CARD_ERRORS != 0 {
            self.reset(0x06)?;
            return Err(Error::Device(status));
        }
        self.event(READ_READY)?;
        for word in data.chunks_exact_mut(4) {
            word.copy_from_slice(&self.regs.read32(BUFFER).to_le_bytes());
        }
        self.event(TRANSFER_DONE)
    }

    fn write_data(&mut self, argument: u32, data: &[u8; SECTOR]) -> Result<()> {
        self.idle(INHIBIT_COMMAND | INHIBIT_DATA)?;
        self.regs.write16(BLOCK_SIZE, SECTOR as u16);
        self.regs.write16(BLOCK_COUNT, 1);
        self.regs.write16(TRANSFER_MODE, 0);
        let status = self.command(24, argument, SHORT | DATA)?[0];
        if status & CARD_ERRORS != 0 {
            self.reset(0x06)?;
            return Err(Error::Device(status));
        }
        self.event(WRITE_READY)?;
        for word in data.chunks_exact(4) {
            let word = u32::from_le_bytes([word[0], word[1], word[2], word[3]]);
            self.regs.write32(BUFFER, word);
        }
        self.event(TRANSFER_DONE)?;
        // The card programs its memory after taking the data; wait until it has.
        for _ in 0..SECOND / 100 {
            let status = self.command(13, self.rca << 16, SHORT)?[0];
            if status & CARD_ERRORS != 0 {
                return Err(Error::Device(status));
            }
            // Ready for data and back in the transfer state.
            if status & 1 << 8 != 0 && status >> 9 & 0xf == 4 {
                return Ok(());
            }
            self.delay.delay_us(100);
        }
        Err(Error::Timeout)
    }

    fn address(&self, lba: u64) -> core::result::Result<u32, BlockError> {
        if lba >= self.sectors {
            return Err(BlockError::OutOfRange);
        }
        let address = if self.block_addressed {
            lba
        } else {
            lba * SECTOR as u64
        };
        u32::try_from(address).map_err(|_| BlockError::OutOfRange)
    }
}

/// Sectors described by the CSD register, as the controller presents it (the register
/// without its lowest byte).
fn capacity(csd: &[u32; 4]) -> u64 {
    // Bit numbers are those of the specification.
    let bits = |from: u32, count: u32| -> u64 {
        let all = csd
            .iter()
            .rev()
            .fold(0u128, |v, &w| v << 32 | u128::from(w));
        (all >> (from - 8)) as u64 & ((1 << count) - 1)
    };
    if bits(126, 2) == 1 {
        (bits(48, 22) + 1) * 1024
    } else {
        let blocks = (bits(62, 12) + 1) << (bits(47, 3) + 2);
        (blocks << bits(80, 4)) / SECTOR as u64
    }
}

impl<R: Registers, D: Delay> BlockDevice for Sdhci<R, D> {
    fn sectors(&self) -> u64 {
        self.sectors
    }
    fn read(&mut self, lba: u64, buf: &mut [u8; SECTOR]) -> core::result::Result<(), BlockError> {
        let address = self.address(lba)?;
        self.read_data(17, address, buf).map_err(|_| BlockError::Io)
    }
    fn write(&mut self, lba: u64, buf: &[u8; SECTOR]) -> core::result::Result<(), BlockError> {
        let address = self.address(lba)?;
        self.write_data(address, buf).map_err(|_| BlockError::Io)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::NoDelay;

    #[derive(Clone, Copy, PartialEq)]
    enum Card {
        Sdhc,
        Sdsc,
        Emmc,
        None,
    }

    /// A controller and card, as far as the driver looks.
    struct Fake {
        card: Card,
        disk: Vec<u8>,
        status: u32,
        response: [u32; 4],
        argument: u32,
        buffer: Vec<u8>,
        at: usize,
        writing: Option<usize>,
        stuck_reset: bool,
    }

    impl Fake {
        fn new(card: Card) -> Self {
            Fake {
                card,
                disk: vec![0; 2048 * SECTOR],
                status: 0,
                response: [0; 4],
                argument: 0,
                buffer: Vec::new(),
                at: 0,
                writing: None,
                stuck_reset: false,
            }
        }

        fn csd(&self) -> [u32; 4] {
            let mut v = 0u128;
            let mut set = |from: u32, value: u64| v |= u128::from(value) << (from - 8);
            if self.card == Card::Sdsc {
                // 2048 sectors: (255 + 1) << (1 + 2) blocks of 512 bytes.
                set(80, 9);
                set(62, 255);
                set(47, 1);
            } else {
                set(126, 1);
                set(48, 1); // 2048 sectors
            }
            core::array::from_fn(|i| (v >> (32 * i)) as u32)
        }

        fn offset(&self) -> usize {
            match self.card {
                Card::Sdsc => self.argument as usize,
                _ => self.argument as usize * SECTOR,
            }
        }

        fn execute(&mut self, index: u16) {
            self.status |= COMMAND_DONE;
            self.response = [1 << 8 | 4 << 9, 0, 0, 0];
            let ignored = match self.card {
                Card::Emmc => matches!(index, 55 | 41) || (index == 8 && self.argument == 0x1aa),
                _ => index == 1,
            };
            if ignored {
                self.status = ANY_ERROR | COMMAND_TIMEOUT;
                return;
            }
            let block_bit = if self.card == Card::Sdsc { 0 } else { 1 << 30 };
            match index {
                8 if self.card != Card::Emmc => self.response[0] = self.argument,
                8 => {
                    self.buffer = vec![0; SECTOR];
                    self.buffer[212..216].copy_from_slice(&2048u32.to_le_bytes());
                    self.at = 0;
                    self.status |= READ_READY | TRANSFER_DONE;
                }
                41 | 1 => self.response[0] = 1 << 31 | block_bit,
                3 => self.response[0] = 0x1234 << 16,
                9 => self.response = self.csd(),
                17 => {
                    let at = self.offset();
                    self.buffer = self.disk[at..at + SECTOR].to_vec();
                    self.at = 0;
                    self.status |= READ_READY | TRANSFER_DONE;
                }
                24 => {
                    self.writing = Some(self.offset());
                    self.buffer.clear();
                    self.status |= WRITE_READY;
                }
                _ => {}
            }
        }
    }

    impl Registers for Fake {
        fn read8(&mut self, o: usize) -> u8 {
            u8::from(o == RESET && self.stuck_reset)
        }
        fn read16(&mut self, o: usize) -> u16 {
            match o {
                CLOCK => 2,
                VERSION => 2,
                _ => 0,
            }
        }
        fn read32(&mut self, o: usize) -> u32 {
            match o {
                STATUS => self.status,
                PRESENT if self.card != Card::None => CARD_PRESENT,
                CAPABILITIES => 1 << 24 | 50 << 8,
                BUFFER => {
                    let w = self.buffer[self.at..self.at + 4].try_into().unwrap();
                    self.at += 4;
                    u32::from_le_bytes(w)
                }
                o if (RESPONSE..RESPONSE + 16).contains(&o) => self.response[(o - RESPONSE) / 4],
                _ => 0,
            }
        }
        fn write8(&mut self, _: usize, _: u8) {}
        fn write16(&mut self, o: usize, v: u16) {
            if o == COMMAND {
                self.execute(v >> 8);
            }
        }
        fn write32(&mut self, o: usize, v: u32) {
            match o {
                STATUS => self.status &= !v,
                ARGUMENT => self.argument = v,
                BUFFER => {
                    self.buffer.extend_from_slice(&v.to_le_bytes());
                    if let Some(at) = self.writing
                        && self.buffer.len() == SECTOR
                    {
                        self.disk[at..at + SECTOR].copy_from_slice(&self.buffer);
                        self.writing = None;
                        self.status |= TRANSFER_DONE;
                    }
                }
                _ => {}
            }
        }
    }

    #[test]
    fn every_kind_of_card_reads_and_writes() {
        for card in [Card::Sdhc, Card::Sdsc, Card::Emmc] {
            let mut host = Sdhci::new(Fake::new(card), NoDelay).unwrap();
            let kind = if card == Card::Emmc {
                Kind::Mmc
            } else {
                Kind::Sd
            };
            assert_eq!((host.kind, host.sectors()), (kind, 2048));
            let data = core::array::from_fn(|i| i as u8);
            host.write(7, &data).unwrap();
            assert_eq!(host.regs.disk[7 * SECTOR..8 * SECTOR], data);
            let mut back = [0; SECTOR];
            host.read(7, &mut back).unwrap();
            assert_eq!(back, data);
            assert_eq!(host.read(2048, &mut back), Err(BlockError::OutOfRange));
        }
    }

    #[test]
    fn missing_card_and_dead_controller_are_errors_not_hangs() {
        assert_eq!(
            Sdhci::new(Fake::new(Card::None), NoDelay).err(),
            Some(Error::Absent)
        );
        let dead = Fake {
            stuck_reset: true,
            ..Fake::new(Card::Sdhc)
        };
        assert_eq!(Sdhci::new(dead, NoDelay).err(), Some(Error::Timeout));
    }
}
