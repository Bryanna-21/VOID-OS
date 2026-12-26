//! A sector cache in front of a block device. Reads are served from memory when they can
//! be; writes go straight through, so the order in which a filesystem writes, which is
//! what protects it from a power cut, is preserved.
use alloc::boxed::Box;
use alloc::vec::Vec;
use nebula_drivers::storage::block::Result;
use nebula_drivers::storage::{BlockDevice, SECTOR};

struct Line {
    lba: u64,
    used: u64,
    data: Box<[u8; SECTOR]>,
}

pub struct Cache<D> {
    pub device: D,
    lines: Vec<Line>,
    capacity: usize,
    clock: u64,
}

impl<D: BlockDevice> Cache<D> {
    pub fn new(device: D, capacity: usize) -> Self {
        Cache {
            device,
            lines: Vec::new(),
            capacity,
            clock: 0,
        }
    }

    fn find(&mut self, lba: u64) -> Option<&mut Line> {
        self.clock += 1;
        let line = self.lines.iter_mut().find(|l| l.lba == lba)?;
        line.used = self.clock;
        Some(line)
    }

    fn keep(&mut self, lba: u64, data: &[u8; SECTOR]) {
        self.clock += 1;
        if let Some(line) = self.find(lba) {
            *line.data = *data;
        } else if self.lines.len() < self.capacity {
            self.lines.push(Line {
                lba,
                used: self.clock,
                data: Box::new(*data),
            });
        } else if let Some(oldest) = self.lines.iter_mut().min_by_key(|l| l.used) {
            oldest.lba = lba;
            oldest.used = self.clock;
            *oldest.data = *data;
        }
    }
}

impl<D: BlockDevice> BlockDevice for Cache<D> {
    fn sectors(&self) -> u64 {
        self.device.sectors()
    }
    fn read(&mut self, lba: u64, buf: &mut [u8; SECTOR]) -> Result<()> {
        if let Some(line) = self.find(lba) {
            *buf = *line.data;
            return Ok(());
        }
        self.device.read(lba, buf)?;
        self.keep(lba, buf);
        Ok(())
    }
    fn write(&mut self, lba: u64, buf: &[u8; SECTOR]) -> Result<()> {
        // What is on the disk after a failed write is unknown, so forget the copy first.
        self.lines.retain(|l| l.lba != lba);
        self.device.write(lba, buf)?;
        self.keep(lba, buf);
        Ok(())
    }
    fn flush(&mut self) -> Result<()> {
        self.device.flush()
    }
}
