//! Universal Flash Storage through the standard host controller (UFSHCI), one request at
//! a time, polled. Uses logical unit 0.
//!
//! The DMA region must be coherent: uncached, or on a bus that snoops the caches. A real
//! phone's controller also needs its maker's clock and PHY setup, which is not here.
use super::{BlockDevice, BlockError, SECTOR};
use crate::{Delay, Error, Registers, Result, wait_for};
use core::sync::atomic::{Ordering::SeqCst, fence};

const STATUS: usize = 0x20; // interrupt status
const INTERRUPTS: usize = 0x24;
const HOST_STATUS: usize = 0x30;
const ENABLE: usize = 0x34;
const LIST: usize = 0x50;
const DOORBELL: usize = 0x58;
const LIST_CLEAR: usize = 0x5c;
const LIST_RUN: usize = 0x60;
const TASK_LIST: usize = 0x70;
const TASK_RUN: usize = 0x80;
const UIC_COMMAND: usize = 0x90;
const UIC_ARGUMENT: usize = 0x94;

const UIC_DONE: u32 = 0x400;
/// UIC error, device fatal, controller fatal and system bus errors.
const FAILURES: u32 = 0x4 | 0x800 | 0x1_0000 | 0x2_0000;
const DEVICE_PRESENT: u32 = 0x1;
const LIST_READY: u32 = 0x2;
const UIC_READY: u32 = 0x8;
const LINK_STARTUP: u32 = 0x16;
const SECOND: u32 = 1_000_000;

/// Bytes of DMA memory the driver needs, aligned to 4 KiB.
pub const DMA_BYTES: usize = 3 * 4096;
const TASKS: usize = 0x400;
const COMMAND: usize = 0x1000;
const RESPONSE: usize = 0x1200;
const TABLE: usize = 0x1400;
const DATA: usize = 0x2000;
const UNIT: usize = 4096;

/// Memory that both the processor and the device use.
pub struct DmaRegion {
    cpu: *mut u8,
    device: u64,
}

impl DmaRegion {
    /// # Safety
    /// `cpu` must point to `DMA_BYTES` of coherent memory that the device sees at
    /// `device`, owned by this value alone.
    pub unsafe fn new(cpu: *mut u8, device: u64) -> Self {
        DmaRegion { cpu, device }
    }
    fn put(&mut self, at: usize, bytes: &[u8]) {
        assert!(at + bytes.len() <= DMA_BYTES);
        // SAFETY: in range; the region is ours.
        unsafe { core::ptr::copy_nonoverlapping(bytes.as_ptr(), self.cpu.add(at), bytes.len()) }
    }
    fn get(&self, at: usize, bytes: &mut [u8]) {
        assert!(at + bytes.len() <= DMA_BYTES);
        // SAFETY: as above.
        unsafe { core::ptr::copy_nonoverlapping(self.cpu.add(at), bytes.as_mut_ptr(), bytes.len()) }
    }
    fn byte(&self, at: usize) -> u8 {
        assert!(at < DMA_BYTES);
        // SAFETY: as above; volatile because the device writes it.
        unsafe { core::ptr::read_volatile(self.cpu.add(at)) }
    }
    fn zero(&mut self, at: usize, length: usize) {
        assert!(at + length <= DMA_BYTES);
        // SAFETY: as above.
        unsafe { core::ptr::write_bytes(self.cpu.add(at), 0, length) }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Direction {
    None = 0,
    ToDevice = 1,
    FromDevice = 2,
}

pub struct Ufs<R, D> {
    regs: R,
    delay: D,
    dma: DmaRegion,
    /// Bytes in a logical block of the device.
    block: usize,
    blocks: u64,
    /// The block now in the data buffer.
    held: Option<u64>,
}

impl<R: Registers, D: Delay> Ufs<R, D> {
    pub fn new(regs: R, delay: D, dma: DmaRegion) -> Result<Self> {
        let mut ufs = Ufs {
            regs,
            delay,
            dma,
            block: UNIT,
            blocks: 0,
            held: None,
        };
        ufs.start()?;
        ufs.ready()?;
        ufs.capacity()?;
        Ok(ufs)
    }

    fn wait(&mut self, offset: usize, mask: u32, value: u32) -> Result<()> {
        let regs = &mut self.regs;
        wait_for(&mut self.delay, SECOND, || {
            Ok(regs.read32(offset) & mask == value)
        })
    }

    fn start(&mut self) -> Result<()> {
        self.regs.write32(ENABLE, 0);
        self.wait(ENABLE, 1, 0)?;
        self.regs.write32(ENABLE, 1);
        self.wait(ENABLE, 1, 1)?;
        self.regs.write32(INTERRUPTS, 0); // polled
        self.wait(HOST_STATUS, UIC_READY, UIC_READY)?;

        self.regs.write32(STATUS, !0);
        for i in 0..3 {
            self.regs.write32(UIC_ARGUMENT + i * 4, 0);
        }
        self.regs.write32(UIC_COMMAND, LINK_STARTUP);
        self.wait(STATUS, UIC_DONE, UIC_DONE)?;
        self.regs.write32(STATUS, UIC_DONE);
        let result = self.regs.read32(UIC_ARGUMENT + 4) & 0xff;
        if result != 0 {
            return Err(Error::Device(result));
        }
        if self.regs.read32(HOST_STATUS) & DEVICE_PRESENT == 0 {
            return Err(Error::Absent);
        }

        self.dma.zero(0, DMA_BYTES);
        for (register, address) in [(LIST, 0), (TASK_LIST, TASKS)] {
            let at = self.dma.device + address as u64;
            self.regs.write32(register, at as u32);
            self.regs.write32(register + 4, (at >> 32) as u32);
        }
        self.regs.write32(LIST_RUN, 1);
        self.regs.write32(TASK_RUN, 1);
        self.wait(HOST_STATUS, LIST_READY, LIST_READY)
    }

    /// Run the request whose command is in the command area; `length` bytes of data.
    fn submit(&mut self, direction: Direction, length: usize) -> Result<()> {
        let entries = u32::from(length > 0);
        if length > 0 {
            let at = self.dma.device + DATA as u64;
            let mut entry = [0; 16];
            entry[..8].copy_from_slice(&at.to_le_bytes());
            entry[12..].copy_from_slice(&(length as u32 - 1).to_le_bytes());
            self.dma.put(TABLE, &entry);
        }
        let command = self.dma.device + COMMAND as u64;
        let descriptor = [
            // UFS storage command, direction, interrupt.
            1 << 28 | (direction as u32) << 25 | 1 << 24,
            0,
            0x0f, // status: not yet set
            0,
            command as u32,
            (command >> 32) as u32,
            // Response length and offset, table length and offset, in words.
            128 | 128 << 16,
            entries | 256 << 16,
        ];
        for (i, word) in descriptor.iter().enumerate() {
            self.dma.put(i * 4, &word.to_le_bytes());
        }
        self.dma.zero(RESPONSE, 512);
        self.regs.write32(STATUS, !0);
        fence(SeqCst);
        self.regs.write32(DOORBELL, 1);

        let regs = &mut self.regs;
        let done = wait_for(&mut self.delay, 5 * SECOND, || {
            let status = regs.read32(STATUS);
            if status & FAILURES != 0 {
                return Err(Error::Device(status));
            }
            Ok(regs.read32(DOORBELL) & 1 == 0)
        });
        if let Err(e) = done {
            self.regs.write32(LIST_CLEAR, !1);
            return Err(e);
        }
        fence(SeqCst);
        match self.dma.byte(8) {
            0 => Ok(()),
            status => Err(Error::Device(u32::from(status))),
        }
    }

    /// Put a request header in the command area.
    fn prepare(&mut self, kind: u8, flags: u8) {
        self.dma.zero(COMMAND, 512);
        self.dma.put(COMMAND, &[kind, flags]);
    }

    fn expect(&self, kind: u8) -> Result<()> {
        if self.dma.byte(RESPONSE) != kind {
            return Err(Error::Protocol);
        }
        Ok(())
    }

    /// Read or set a device flag; returns its value after a read.
    fn flag(&mut self, set: bool, flag: u8) -> Result<bool> {
        self.prepare(0x16, 0); // query request
        self.dma.put(COMMAND + 5, &[if set { 0x81 } else { 0x01 }]);
        self.dma.put(COMMAND + 12, &[if set { 6 } else { 5 }, flag]);
        self.submit(Direction::None, 0)?;
        self.expect(0x36)?;
        match self.dma.byte(RESPONSE + 6) {
            0 => Ok(self.dma.byte(RESPONSE + 23) != 0),
            code => Err(Error::Device(u32::from(code))),
        }
    }

    fn ready(&mut self) -> Result<()> {
        self.prepare(0x00, 0); // NOP OUT
        self.submit(Direction::None, 0)?;
        self.expect(0x20)?;
        const DEVICE_INIT: u8 = 1;
        self.flag(true, DEVICE_INIT)?;
        for _ in 0..1000 {
            if !self.flag(false, DEVICE_INIT)? {
                return Ok(());
            }
            self.delay.delay_us(1000);
        }
        Err(Error::Timeout)
    }

    fn scsi_once(&mut self, cdb: &[u8], direction: Direction, length: usize) -> Result<()> {
        let flags = match direction {
            Direction::None => 0,
            Direction::ToDevice => 0x20,
            Direction::FromDevice => 0x40,
        };
        self.prepare(0x01, flags);
        self.dma.put(COMMAND + 12, &(length as u32).to_be_bytes());
        self.dma.put(COMMAND + 16, cdb);
        self.submit(direction, length)?;
        self.expect(0x21)?;
        match (self.dma.byte(RESPONSE + 6), self.dma.byte(RESPONSE + 7)) {
            (0, 0) => Ok(()),
            (_, status) => Err(Error::Device(u32::from(status))),
        }
    }

    /// A SCSI command, repeated past the notices a unit gives after it starts.
    fn scsi(&mut self, cdb: &[u8], direction: Direction, length: usize) -> Result<()> {
        let mut result = self.scsi_once(cdb, direction, length);
        for _ in 0..3 {
            // 2 is "check condition".
            if result != Err(Error::Device(2)) {
                break;
            }
            result = self.scsi_once(cdb, direction, length);
        }
        result
    }

    fn capacity(&mut self) -> Result<()> {
        self.scsi(&[0x00, 0, 0, 0, 0, 0], Direction::None, 0)?; // test unit ready
        self.scsi(&[0x25, 0, 0, 0, 0, 0, 0, 0, 0, 0], Direction::FromDevice, 8)?;
        let mut data = [0; 8];
        self.dma.get(DATA, &mut data);
        let last = u32::from_be_bytes([data[0], data[1], data[2], data[3]]);
        let size = u32::from_be_bytes([data[4], data[5], data[6], data[7]]) as usize;
        if !matches!(size, 512 | 4096) {
            return Err(Error::Unsupported);
        }
        self.block = size;
        self.blocks = u64::from(last) + 1;
        Ok(())
    }

    fn move_block(&mut self, opcode: u8, block: u64, direction: Direction) -> Result<()> {
        let block = u32::try_from(block).map_err(|_| Error::Invalid)?;
        let [a, b, c, d] = block.to_be_bytes();
        self.scsi(&[opcode, 0, a, b, c, d, 0, 0, 1, 0], direction, self.block)
    }

    /// Bring the block holding sector `lba` into the buffer; returns the offset in it.
    fn load(&mut self, lba: u64) -> core::result::Result<usize, BlockError> {
        if lba >= self.sectors() {
            return Err(BlockError::OutOfRange);
        }
        let per = (self.block / SECTOR) as u64;
        if self.held != Some(lba / per) {
            self.held = None;
            self.move_block(0x28, lba / per, Direction::FromDevice)
                .map_err(|_| BlockError::Io)?;
            self.held = Some(lba / per);
        }
        Ok((lba % per) as usize * SECTOR)
    }
}

impl<R: Registers, D: Delay> BlockDevice for Ufs<R, D> {
    fn sectors(&self) -> u64 {
        self.blocks * (self.block / SECTOR) as u64
    }
    fn read(&mut self, lba: u64, buf: &mut [u8; SECTOR]) -> core::result::Result<(), BlockError> {
        let at = self.load(lba)?;
        self.dma.get(DATA + at, buf);
        Ok(())
    }
    fn write(&mut self, lba: u64, buf: &[u8; SECTOR]) -> core::result::Result<(), BlockError> {
        // The rest of the block is written back unchanged.
        let at = self.load(lba)?;
        self.dma.put(DATA + at, buf);
        let block = lba / (self.block / SECTOR) as u64;
        self.held = None;
        self.move_block(0x2a, block, Direction::ToDevice)
            .map_err(|_| BlockError::Io)?;
        self.held = Some(block);
        Ok(())
    }
    fn flush(&mut self) -> core::result::Result<(), BlockError> {
        self.scsi(&[0x35, 0, 0, 0, 0, 0, 0, 0, 0, 0], Direction::None, 0)
            .map_err(|_| BlockError::Io)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::NoDelay;

    /// Registers that hold what is written and never do anything.
    struct Dead;
    impl Registers for Dead {
        fn read8(&mut self, _: usize) -> u8 {
            0
        }
        fn read16(&mut self, _: usize) -> u16 {
            0
        }
        fn read32(&mut self, _: usize) -> u32 {
            0
        }
        fn write8(&mut self, _: usize, _: u8) {}
        fn write16(&mut self, _: usize, _: u16) {}
        fn write32(&mut self, _: usize, _: u32) {}
    }

    #[test]
    fn a_dead_controller_is_an_error_not_a_hang() {
        let mut memory = vec![0u8; DMA_BYTES];
        // SAFETY: the vector outlives the driver and nothing else uses it.
        let dma = unsafe { DmaRegion::new(memory.as_mut_ptr(), 0) };
        assert_eq!(Ufs::new(Dead, NoDelay, dma).err(), Some(Error::Timeout));
    }
}
