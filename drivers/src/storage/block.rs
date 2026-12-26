//! The block device trait every storage driver implements, a disk in memory, a disk
//! shared between users, and partition tables (GPT and MBR).
use alloc::rc::Rc;
use alloc::vec;
use alloc::vec::Vec;
use core::cell::RefCell;

pub const SECTOR: usize = 512;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockError {
    /// The device failed or did not answer.
    Io,
    /// The sector is past the end.
    OutOfRange,
}

pub type Result<T> = core::result::Result<T, BlockError>;

pub trait BlockDevice {
    /// Size in 512-byte sectors.
    fn sectors(&self) -> u64;
    fn read(&mut self, lba: u64, buf: &mut [u8; SECTOR]) -> Result<()>;
    fn write(&mut self, lba: u64, buf: &[u8; SECTOR]) -> Result<()>;
    /// Make earlier writes durable.
    fn flush(&mut self) -> Result<()> {
        Ok(())
    }
}

impl<D: BlockDevice + ?Sized> BlockDevice for alloc::boxed::Box<D> {
    fn sectors(&self) -> u64 {
        (**self).sectors()
    }
    fn read(&mut self, lba: u64, buf: &mut [u8; SECTOR]) -> Result<()> {
        (**self).read(lba, buf)
    }
    fn write(&mut self, lba: u64, buf: &[u8; SECTOR]) -> Result<()> {
        (**self).write(lba, buf)
    }
    fn flush(&mut self) -> Result<()> {
        (**self).flush()
    }
}

/// A disk held in memory.
pub struct MemDisk(pub Vec<u8>);

impl MemDisk {
    pub fn new(sectors: usize) -> Self {
        MemDisk(vec![0; sectors * SECTOR])
    }
}

impl BlockDevice for MemDisk {
    fn sectors(&self) -> u64 {
        (self.0.len() / SECTOR) as u64
    }
    fn read(&mut self, lba: u64, buf: &mut [u8; SECTOR]) -> Result<()> {
        if lba >= self.sectors() {
            return Err(BlockError::OutOfRange);
        }
        buf.copy_from_slice(&self.0[lba as usize * SECTOR..][..SECTOR]);
        Ok(())
    }
    fn write(&mut self, lba: u64, buf: &[u8; SECTOR]) -> Result<()> {
        if lba >= self.sectors() {
            return Err(BlockError::OutOfRange);
        }
        self.0[lba as usize * SECTOR..][..SECTOR].copy_from_slice(buf);
        Ok(())
    }
}

/// A range of sectors of another device.
pub struct Partition<D> {
    pub device: D,
    pub start: u64,
    pub length: u64,
}

impl<D: BlockDevice> BlockDevice for Partition<D> {
    fn sectors(&self) -> u64 {
        self.length
    }
    fn read(&mut self, lba: u64, buf: &mut [u8; SECTOR]) -> Result<()> {
        if lba >= self.length {
            return Err(BlockError::OutOfRange);
        }
        self.device.read(self.start + lba, buf)
    }
    fn write(&mut self, lba: u64, buf: &[u8; SECTOR]) -> Result<()> {
        if lba >= self.length {
            return Err(BlockError::OutOfRange);
        }
        self.device.write(self.start + lba, buf)
    }
    fn flush(&mut self) -> Result<()> {
        self.device.flush()
    }
}

/// One disk used by several owners, such as the volumes of its partitions. For use on
/// one CPU at a time (the kernel lock).
pub struct Shared<D>(Rc<RefCell<D>>);

impl<D> Shared<D> {
    pub fn new(device: D) -> Self {
        Shared(Rc::new(RefCell::new(device)))
    }
}

impl<D> Clone for Shared<D> {
    fn clone(&self) -> Self {
        Shared(self.0.clone())
    }
}

impl<D: BlockDevice> BlockDevice for Shared<D> {
    fn sectors(&self) -> u64 {
        self.0.borrow().sectors()
    }
    fn read(&mut self, lba: u64, buf: &mut [u8; SECTOR]) -> Result<()> {
        self.0.borrow_mut().read(lba, buf)
    }
    fn write(&mut self, lba: u64, buf: &[u8; SECTOR]) -> Result<()> {
        self.0.borrow_mut().write(lba, buf)
    }
    fn flush(&mut self) -> Result<()> {
        self.0.borrow_mut().flush()
    }
}

fn le32(b: &[u8]) -> u32 {
    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
}
fn le64(b: &[u8]) -> u64 {
    u64::from(le32(b)) | u64::from(le32(&b[4..])) << 32
}

/// CRC-32 as used by GPT.
fn crc32(data: &[u8]) -> u32 {
    !data.iter().fold(!0u32, |crc, &byte| {
        (0..8).fold(crc ^ u32::from(byte), |c, _| {
            c >> 1 ^ (0xedb8_8320 & (c & 1).wrapping_neg())
        })
    })
}

/// The partitions of the GPT whose header is at sector `at`, or `None` if it is not a
/// sound one.
fn gpt(d: &mut impl BlockDevice, at: u64) -> Option<Vec<(u64, u64)>> {
    let mut h = [0u8; SECTOR];
    d.read(at, &mut h).ok()?;
    let size = le32(&h[12..]) as usize;
    if &h[..8] != b"EFI PART" || !(92..=SECTOR).contains(&size) || le64(&h[24..]) != at {
        return None;
    }
    let stored = le32(&h[16..]);
    let mut copy = h;
    copy[16..20].fill(0);
    if crc32(&copy[..size]) != stored {
        return None;
    }
    let (table, count) = (le64(&h[72..]), le32(&h[80..]) as usize);
    let entry = le32(&h[84..]) as usize;
    if count > 256 || !matches!(entry, 128 | 256 | 512) {
        return None;
    }
    let mut entries = vec![0u8; (count * entry).next_multiple_of(SECTOR)];
    for (i, chunk) in entries.chunks_exact_mut(SECTOR).enumerate() {
        let mut s = [0u8; SECTOR];
        d.read(table.checked_add(i as u64)?, &mut s).ok()?;
        chunk.copy_from_slice(&s);
    }
    if crc32(&entries[..count * entry]) != le32(&h[88..]) {
        return None;
    }
    let sectors = d.sectors();
    let used = entries[..count * entry]
        .chunks_exact(entry)
        .filter_map(|e| {
            let (first, last) = (le64(&e[32..]), le64(&e[40..]));
            let ok =
                e[..16].iter().any(|&b| b != 0) && first > 1 && first <= last && last < sectors;
            ok.then(|| (first, last - first + 1))
        });
    Some(used.collect())
}

/// The used entries of an MBR partition table in `sector` 0, as (type, start, length).
/// Entries that do not fit on a disk of `sectors` sectors are left out.
fn mbr(sector: &[u8; SECTOR], sectors: u64) -> Vec<(u8, u64, u64)> {
    let mut found = Vec::new();
    if sector[510..] != [0x55, 0xaa] {
        return found;
    }
    for e in sector[446..510].chunks_exact(16) {
        let (status, kind) = (e[0], e[4]);
        let (start, length) = (u64::from(le32(&e[8..])), u64::from(le32(&e[12..])));
        // A filesystem's own boot sector has code here; the status byte tells them apart.
        let plausible = status == 0 || status == 0x80;
        if plausible && kind != 0 && start != 0 && length != 0 && start + length <= sectors {
            found.push((kind, start, length));
        }
    }
    found
}

/// The partitions of a disk as (first sector, length), in disk order. Ranges that
/// overlap an earlier one are left out, so that two volumes never share a sector.
/// Extended (logical) MBR partitions are not followed.
pub fn partitions(d: &mut impl BlockDevice) -> Vec<(u64, u64)> {
    let mut first = [0u8; SECTOR];
    if d.read(0, &mut first).is_err() {
        return Vec::new();
    }
    let sectors = d.sectors();
    let old = mbr(&first, sectors);
    let mut found = if old.iter().any(|p| p.0 == 0xee) {
        // A protective MBR: the real table is the GPT, with a copy at the end.
        gpt(d, 1)
            .or_else(|| gpt(d, sectors.saturating_sub(1)))
            .unwrap_or_default()
    } else {
        old.into_iter()
            .filter(|p| !matches!(p.0, 0x05 | 0x0f | 0x85))
            .map(|p| (p.1, p.2))
            .collect()
    };
    found.sort_unstable();
    let mut end = 0;
    found.retain(|&(start, length)| {
        let free = start >= end;
        if free {
            end = start + length;
        }
        free
    });
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partitions_stay_inside_their_range() {
        let mut p = Partition {
            device: MemDisk::new(8),
            start: 2,
            length: 3,
        };
        p.write(2, &[7; SECTOR]).unwrap();
        assert_eq!(p.write(3, &[7; SECTOR]), Err(BlockError::OutOfRange));
        let mut b = [0; SECTOR];
        p.device.read(4, &mut b).unwrap();
        assert_eq!(b, [7; SECTOR]);
    }

    #[test]
    fn mbr_entries_are_checked() {
        let mut d = MemDisk::new(100);
        assert!(partitions(&mut d).is_empty());
        d.0[510..512].copy_from_slice(&[0x55, 0xaa]);
        d.0[446 + 4] = 0x0c;
        d.0[446 + 8] = 10;
        d.0[446 + 12] = 50;
        // A second entry over the first one.
        d.0[462 + 4] = 0x83;
        d.0[462 + 8] = 20;
        d.0[462 + 12] = 5;
        assert_eq!(partitions(&mut d), [(10, 50)]);
        d.0[446 + 12] = 200;
        assert_eq!(partitions(&mut d), [(20, 5)], "past the end");
        d.0[462] = 0x33;
        assert!(partitions(&mut d).is_empty(), "not a partition table");
    }

    #[test]
    fn crc_known_answer() {
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
    }
}
