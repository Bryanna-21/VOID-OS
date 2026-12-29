//! FAT32 with long file names: read and write. 512-byte sectors only.
use crate::{Directories, Entry, FsError, Result, get16, get32, put16, put32};
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use nebula_drivers::storage::{BlockDevice, SECTOR};

const END: u32 = 0x0fff_fff8;
const BAD: u32 = 0x0fff_fff7;
const MASK: u32 = 0x0fff_ffff;
const RECORD: usize = 32;
const PER_SECTOR: u64 = (SECTOR / RECORD) as u64;
const ATTR_VOLUME: u8 = 0x08;
const ATTR_DIR: u8 = 0x10;
const ATTR_ARCHIVE: u8 = 0x20;
const ATTR_LONG: u8 = 0x0f;
const DELETED: u8 = 0xe5;
/// Bytes of the file name in a long-name record.
const LONG_AT: [usize; 13] = [1, 3, 5, 7, 9, 14, 16, 18, 20, 22, 24, 28, 30];
/// Now as FAT stores it: the date, then the time to the nearest two seconds.
fn stamp() -> (u16, u16) {
    let t = crate::calendar::date_time(u64::from(crate::now()));
    let year = t.year.clamp(1980, 2107) - 1980;
    (
        ((year << 9) | (t.month << 5) | t.day) as u16,
        ((t.hour << 11) | (t.minute << 5) | (t.second / 2)) as u16,
    )
}
const ROOT: u64 = 0;

/// Where a directory record is: sector number and position in it.
#[derive(Clone, Copy, PartialEq)]
struct Slot(u64, u64);

impl Slot {
    fn node(self) -> u64 {
        self.0 * PER_SECTOR + self.1
    }
    fn of(node: u64) -> Slot {
        Slot(node / PER_SECTOR, node % PER_SECTOR)
    }
}

/// A directory entry with every record that belongs to it.
struct Found {
    name: String,
    short: [u8; 11],
    record: [u8; RECORD],
    /// Long-name records first, the short record last.
    slots: Vec<Slot>,
}

impl Found {
    fn cluster(&self) -> u32 {
        first_cluster(&self.record)
    }
    fn is_dir(&self) -> bool {
        self.record[11] & ATTR_DIR != 0
    }
    fn node(&self) -> u64 {
        self.slots.last().map_or(ROOT, |s| s.node())
    }
}

fn first_cluster(r: &[u8]) -> u32 {
    u32::from(get16(r, 20)) << 16 | u32::from(get16(r, 26))
}
fn set_cluster(r: &mut [u8], c: u32) {
    put16(r, 20, (c >> 16) as u16);
    put16(r, 26, c as u16);
}

fn checksum(short: &[u8; 11]) -> u8 {
    short
        .iter()
        .fold(0u8, |sum, &c| sum.rotate_right(1).wrapping_add(c))
}

/// The 8.3 name of a record as text, honouring the lower-case flags.
fn short_text(r: &[u8]) -> String {
    let part = |bytes: &[u8], lower: bool| -> String {
        let end = bytes.iter().rposition(|&b| b != b' ').map_or(0, |i| i + 1);
        bytes[..end]
            .iter()
            .map(|&b| {
                let c = if b.is_ascii() { b as char } else { '_' };
                if lower { c.to_ascii_lowercase() } else { c }
            })
            .collect()
    };
    let mut base = [0u8; 8];
    base.copy_from_slice(&r[..8]);
    if base[0] == 0x05 {
        base[0] = DELETED;
    }
    let mut name = part(&base, r[12] & 0x08 != 0);
    let ext = part(&r[8..11], r[12] & 0x10 != 0);
    if !ext.is_empty() {
        name.push('.');
        name.push_str(&ext);
    }
    name
}

fn valid(name: &[u8]) -> Result<&str> {
    let name = core::str::from_utf8(name).map_err(|_| FsError::BadName)?;
    let bad = |c: char| c < ' ' || "\\/:*?\"<>|".contains(c);
    if name.is_empty()
        || name.encode_utf16().count() > 255
        || name.chars().any(bad)
        || name.ends_with(['.', ' '])
    {
        return Err(FsError::BadName);
    }
    Ok(name)
}

/// `name` as an 8.3 record, if it is one exactly (upper case only).
fn exact_short(name: &str) -> Option<[u8; 11]> {
    let (base, ext) = name.rsplit_once('.').unwrap_or((name, ""));
    let ok = |s: &str, max| {
        s.len() <= max
            && s.bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b"_-".contains(&b))
    };
    if base.is_empty() || !ok(base, 8) || !ok(ext, 3) || (name.contains('.') && ext.is_empty()) {
        return None;
    }
    let mut short = [b' '; 11];
    short[..base.len()].copy_from_slice(base.as_bytes());
    short[8..8 + ext.len()].copy_from_slice(ext.as_bytes());
    Some(short)
}

/// An 8.3 alias `BASE~n.EXT` for a long name.
fn alias(name: &str, n: u32) -> [u8; 11] {
    let clean = |s: &str| -> Vec<u8> {
        s.bytes()
            .filter(|&b| b != b' ' && b != b'.')
            .map(|b| {
                if b.is_ascii_alphanumeric() || b"_-".contains(&b) {
                    b.to_ascii_uppercase()
                } else {
                    b'_'
                }
            })
            .collect()
    };
    let trimmed = name.trim_start_matches('.');
    let (base, ext) = trimmed.rsplit_once('.').unwrap_or((trimmed, ""));
    let (base, ext) = (clean(base), clean(ext));
    let tail = alloc::format!("~{n}");
    let keep = base.len().min(8 - tail.len());
    let mut short = [b' '; 11];
    short[..keep].copy_from_slice(&base[..keep]);
    short[keep..keep + tail.len()].copy_from_slice(tail.as_bytes());
    let e = ext.len().min(3);
    short[8..8 + e].copy_from_slice(&ext[..e]);
    short
}

pub struct Fat32<D> {
    pub disk: D,
    per_cluster: u64,
    fat_start: u64,
    fat_sectors: u64,
    fats: u64,
    /// The one FAT in use when mirroring is off.
    active: Option<u64>,
    data_start: u64,
    clusters: u32,
    root_cluster: u32,
    /// Sector of the free-space hint, if the volume has a usable one.
    info: Option<u64>,
    free_hint: Option<u32>,
    next_free: u32,
}

/// Whether a boot sector describes FAT32.
pub fn is_fat32(b: &[u8; SECTOR]) -> bool {
    b[510..] == [0x55, 0xaa]
        && get16(b, 11) as usize == SECTOR
        && b[13].is_power_of_two()
        && get16(b, 14) != 0
        && (1..=2).contains(&b[16])
        && get16(b, 17) == 0
        && get16(b, 22) == 0
        && get32(b, 36) != 0
}

impl<D: BlockDevice> Fat32<D> {
    /// Returns the disk back on failure.
    pub fn mount(mut disk: D) -> core::result::Result<Self, (FsError, D)> {
        let mut b = [0u8; SECTOR];
        if disk.read(0, &mut b).is_err() {
            return Err((FsError::Io, disk));
        }
        if !is_fat32(&b) {
            return Err((FsError::NotFormatted, disk));
        }
        let per_cluster = u64::from(b[13]);
        let fat_start = u64::from(get16(&b, 14));
        let fats = u64::from(b[16]);
        let total = u64::from(match get16(&b, 19) {
            0 => get32(&b, 32),
            n => u32::from(n),
        });
        let fat_sectors = u64::from(get32(&b, 36));
        let data_start = fat_start + fats * fat_sectors;
        if total > disk.sectors() || data_start >= total {
            return Err((FsError::Corrupt, disk));
        }
        let clusters = ((total - data_start) / per_cluster).min(u64::from(BAD - 2)) as u32;
        let root_cluster = get32(&b, 44);
        if u64::from(clusters + 2) * 4 > fat_sectors * SECTOR as u64
            || !(2..clusters + 2).contains(&root_cluster)
        {
            return Err((FsError::Corrupt, disk));
        }
        let flags = get16(&b, 40);
        let active = (flags & 0x80 != 0).then_some(u64::from(flags & 0x0f));
        if active.is_some_and(|a| a >= fats) {
            return Err((FsError::Corrupt, disk));
        }
        let mut fs = Fat32 {
            disk,
            per_cluster,
            fat_start,
            fat_sectors,
            fats,
            active,
            data_start,
            clusters,
            root_cluster,
            info: None,
            free_hint: None,
            next_free: 2,
        };
        let info = u64::from(get16(&b, 48));
        let mut s = [0u8; SECTOR];
        if info != 0
            && info < fat_start
            && fs.disk.read(info, &mut s).is_ok()
            && get32(&s, 0) == 0x4161_5252
            && get32(&s, 484) == 0x6141_7272
        {
            fs.info = Some(info);
            let free = get32(&s, 488);
            fs.free_hint = (free <= clusters).then_some(free);
            let next = get32(&s, 492);
            if (2..clusters + 2).contains(&next) {
                fs.next_free = next;
            }
        }
        Ok(fs)
    }

    fn cluster_bytes(&self) -> u64 {
        self.per_cluster * SECTOR as u64
    }

    fn cluster_sector(&self, c: u32) -> Result<u64> {
        if !(2..self.clusters + 2).contains(&c) {
            return Err(FsError::Corrupt);
        }
        Ok(self.data_start + u64::from(c - 2) * self.per_cluster)
    }

    fn fat_get(&mut self, c: u32) -> Result<u32> {
        self.cluster_sector(c)?;
        let base = self.fat_start + self.active.unwrap_or(0) * self.fat_sectors;
        let mut b = [0u8; SECTOR];
        self.disk
            .read(base + u64::from(c) * 4 / SECTOR as u64, &mut b)?;
        Ok(get32(&b, c as usize * 4 % SECTOR) & MASK)
    }

    fn fat_set(&mut self, c: u32, value: u32) -> Result<()> {
        self.cluster_sector(c)?;
        let copies = match self.active {
            Some(a) => a..a + 1,
            None => 0..self.fats,
        };
        for copy in copies {
            let at = self.fat_start + copy * self.fat_sectors + u64::from(c) * 4 / SECTOR as u64;
            let o = c as usize * 4 % SECTOR;
            let mut b = [0u8; SECTOR];
            self.disk.read(at, &mut b)?;
            let top = get32(&b, o) & !MASK;
            put32(&mut b, o, top | value);
            self.disk.write(at, &b)?;
        }
        Ok(())
    }

    fn save_info(&mut self) -> Result<()> {
        let Some(at) = self.info else { return Ok(()) };
        let mut b = [0u8; SECTOR];
        self.disk.read(at, &mut b)?;
        put32(&mut b, 488, self.free_hint.unwrap_or(u32::MAX));
        put32(&mut b, 492, self.next_free);
        Ok(self.disk.write(at, &b)?)
    }

    /// The clusters of the chain starting at `first` (none if `first` is 0).
    fn chain(&mut self, first: u32) -> Result<Vec<u32>> {
        let mut list = Vec::new();
        let mut c = first;
        while c != 0 && c < END {
            if list.len() as u32 >= self.clusters {
                return Err(FsError::Corrupt); // a loop
            }
            self.cluster_sector(c)?;
            list.push(c);
            c = self.fat_get(c)?;
        }
        Ok(list)
    }

    /// A zeroed cluster marked as the end of a chain, linked after `previous` if given.
    fn grow(&mut self, previous: Option<u32>) -> Result<u32> {
        for i in 0..self.clusters {
            let c = 2 + (self.next_free - 2 + i) % self.clusters;
            if self.fat_get(c)? != 0 {
                continue;
            }
            let at = self.cluster_sector(c)?;
            for s in 0..self.per_cluster {
                self.disk.write(at + s, &[0; SECTOR])?;
            }
            self.fat_set(c, MASK)?;
            if let Some(p) = previous {
                self.fat_set(p, c)?;
            }
            self.next_free = c;
            self.free_hint = self.free_hint.map(|f| f.saturating_sub(1));
            self.save_info()?;
            return Ok(c);
        }
        Err(FsError::NoSpace)
    }

    fn release(&mut self, first: u32) -> Result<()> {
        for c in self.chain(first)? {
            self.fat_set(c, 0)?;
            self.free_hint = self.free_hint.map(|f| (f + 1).min(self.clusters));
        }
        self.save_info()
    }

    fn record(&mut self, s: Slot) -> Result<[u8; RECORD]> {
        let mut b = [0u8; SECTOR];
        self.disk.read(s.0, &mut b)?;
        let mut r = [0u8; RECORD];
        r.copy_from_slice(&b[s.1 as usize * RECORD..][..RECORD]);
        Ok(r)
    }

    fn set_record(&mut self, s: Slot, r: &[u8; RECORD]) -> Result<()> {
        let mut b = [0u8; SECTOR];
        self.disk.read(s.0, &mut b)?;
        b[s.1 as usize * RECORD..][..RECORD].copy_from_slice(r);
        Ok(self.disk.write(s.0, &b)?)
    }

    /// First cluster of a directory node.
    fn dir_cluster(&mut self, dir: u64) -> Result<u32> {
        if dir == ROOT {
            return Ok(self.root_cluster);
        }
        let r = self.record(Slot::of(dir))?;
        if r[11] & ATTR_DIR == 0 {
            return Err(FsError::NotDirectory);
        }
        Ok(first_cluster(&r))
    }

    fn slots(&mut self, cluster: u32) -> Result<Vec<Slot>> {
        let mut slots = Vec::new();
        for c in self.chain(cluster)? {
            let at = self.cluster_sector(c)?;
            for s in 0..self.per_cluster {
                slots.extend((0..PER_SECTOR).map(|i| Slot(at + s, i)));
            }
            // The format allows at most 65536 records in a directory.
            if slots.len() > 65536 {
                return Err(FsError::Corrupt);
            }
        }
        Ok(slots)
    }

    /// Every entry of a directory, "." and ".." included.
    fn scan(&mut self, dir: u64) -> Result<Vec<Found>> {
        let cluster = self.dir_cluster(dir)?;
        let mut found = Vec::new();
        let mut long: Vec<u16> = Vec::new();
        let mut long_slots = Vec::new();
        // The sequence number expected next, and the checksum of the run.
        let mut expect = (0u8, 0u8);
        for slot in self.slots(cluster)? {
            let r = self.record(slot)?;
            if r[0] == 0 {
                break;
            }
            if r[0] == DELETED {
                long_slots.clear();
                continue;
            }
            if r[11] & 0x3f == ATTR_LONG {
                let seq = r[0] & 0x1f;
                if r[0] & 0x40 != 0 && (1..=20).contains(&seq) {
                    long = vec![0xffff; seq as usize * 13];
                    long_slots.clear();
                    expect = (seq, r[13]);
                }
                if seq == 0 || seq != expect.0 || r[13] != expect.1 {
                    long_slots.clear();
                    expect.0 = 0;
                    continue;
                }
                for (i, &o) in LONG_AT.iter().enumerate() {
                    long[(seq as usize - 1) * 13 + i] = get16(&r, o);
                }
                long_slots.push(slot);
                expect.0 -= 1;
                continue;
            }
            let mut short = [0u8; 11];
            short.copy_from_slice(&r[..11]);
            let complete = !long_slots.is_empty() && expect.0 == 0 && checksum(&short) == expect.1;
            let mut slots = core::mem::take(&mut long_slots);
            if r[11] & ATTR_VOLUME != 0 {
                continue;
            }
            let name = if complete {
                let end = long.iter().position(|&u| u == 0).unwrap_or(long.len());
                char::decode_utf16(long[..end].iter().copied())
                    .map(|c| c.unwrap_or('_'))
                    .collect()
            } else {
                slots.clear();
                short_text(&r)
            };
            slots.push(slot);
            found.push(Found {
                name,
                short,
                record: r,
                slots,
            });
        }
        Ok(found)
    }

    fn find(&mut self, dir: u64, name: &[u8]) -> Result<Found> {
        let name = core::str::from_utf8(name).map_err(|_| FsError::BadName)?;
        let same = |a: &str, b: &str| {
            a.chars()
                .flat_map(char::to_lowercase)
                .eq(b.chars().flat_map(char::to_lowercase))
        };
        self.scan(dir)?
            .into_iter()
            .find(|f| same(&f.name, name) || same(&short_text(&f.record), name))
            .ok_or(FsError::NotFound)
    }

    /// `count` unused records in a row, growing the directory if needed.
    fn room(&mut self, dir: u64, count: usize) -> Result<Vec<Slot>> {
        let cluster = self.dir_cluster(dir)?;
        let mut run = Vec::new();
        let mut ended = false;
        for slot in self.slots(cluster)? {
            let first = self.record(slot)?[0];
            ended |= first == 0;
            if ended || first == DELETED {
                run.push(slot);
                if run.len() == count {
                    return Ok(run);
                }
            } else {
                run.clear();
            }
        }
        loop {
            let last = *self.chain(cluster)?.last().ok_or(FsError::Corrupt)?;
            let new = self.grow(Some(last))?;
            let at = self.cluster_sector(new)?;
            for s in 0..self.per_cluster {
                for i in 0..PER_SECTOR {
                    run.push(Slot(at + s, i));
                    if run.len() == count {
                        return Ok(run);
                    }
                }
            }
        }
    }

    /// The short record of a file node, checked to still be a file.
    fn file_record(&mut self, node: u64) -> Result<[u8; RECORD]> {
        if node == ROOT {
            return Err(FsError::IsDirectory);
        }
        let r = self.record(Slot::of(node))?;
        if r[0] == 0 || r[0] == DELETED {
            return Err(FsError::NotFound);
        }
        if r[11] & (ATTR_DIR | ATTR_VOLUME) != 0 {
            return Err(FsError::IsDirectory);
        }
        Ok(r)
    }

    /// Copy between a cluster chain and `buf`, starting `off` bytes into the chain.
    fn transfer(&mut self, chain: &[u32], off: u64, buf: &mut [u8], write: bool) -> Result<()> {
        let mut done = 0;
        let mut b = [0u8; SECTOR];
        while done < buf.len() {
            let pos = off + done as u64;
            let cluster = *chain
                .get((pos / self.cluster_bytes()) as usize)
                .ok_or(FsError::Corrupt)?;
            let at = self.cluster_sector(cluster)? + pos % self.cluster_bytes() / SECTOR as u64;
            let o = pos as usize % SECTOR;
            let n = (SECTOR - o).min(buf.len() - done);
            if !write || n != SECTOR {
                self.disk.read(at, &mut b)?;
            }
            if write {
                b[o..o + n].copy_from_slice(&buf[done..done + n]);
                self.disk.write(at, &b)?;
            } else {
                buf[done..done + n].copy_from_slice(&b[o..o + n]);
            }
            done += n;
        }
        Ok(())
    }
}

impl<D: BlockDevice> Directories for Fat32<D> {
    fn root(&self) -> u64 {
        ROOT
    }

    fn entries(&mut self, dir: u64) -> Result<Vec<Entry>> {
        Ok(self
            .scan(dir)?
            .into_iter()
            .filter(|f| f.name != "." && f.name != "..")
            .map(|f| Entry {
                node: f.node(),
                directory: f.is_dir(),
                name: f.name.into_bytes(),
            })
            .collect())
    }

    fn child(&mut self, dir: u64, name: &[u8]) -> Result<Entry> {
        let f = self.find(dir, name)?;
        Ok(Entry {
            node: f.node(),
            directory: f.is_dir(),
            name: f.name.into_bytes(),
        })
    }

    fn make(&mut self, dir: u64, name: &[u8], directory: bool) -> Result<u64> {
        let name = valid(name)?;
        let existing = self.scan(dir)?;
        let taken = |s: &[u8; 11]| existing.iter().any(|f| f.short == *s);
        let (short, long) = match exact_short(name) {
            Some(s) if !taken(&s) => (s, Vec::new()),
            _ => {
                let s = (1..1_000_000)
                    .map(|n| alias(name, n))
                    .find(|s| !taken(s))
                    .ok_or(FsError::NoSpace)?;
                (s, name.encode_utf16().collect::<Vec<u16>>())
            }
        };
        let parts = long.len().div_ceil(13);
        // A directory needs its cluster first, so that running out of space leaves nothing.
        let cluster = if directory { self.grow(None)? } else { 0 };
        let slots = match self.room(dir, parts + 1) {
            Ok(s) => s,
            Err(e) => {
                self.release(cluster)?;
                return Err(e);
            }
        };

        let mut record = [0u8; RECORD];
        record[..11].copy_from_slice(&short);
        record[11] = if directory { ATTR_DIR } else { ATTR_ARCHIVE };
        let (date, clock) = stamp();
        for o in [16, 18, 24] {
            put16(&mut record, o, date);
        }
        for o in [14, 22] {
            put16(&mut record, o, clock);
        }
        set_cluster(&mut record, cluster);

        if directory {
            let parent = if dir == ROOT {
                0
            } else {
                self.dir_cluster(dir)?
            };
            let at = self.cluster_sector(cluster)?;
            for (i, (dots, target)) in [(&b".          "[..], cluster), (b"..         ", parent)]
                .into_iter()
                .enumerate()
            {
                let mut r = record;
                r[..11].copy_from_slice(dots);
                set_cluster(&mut r, target);
                self.set_record(Slot(at, i as u64), &r)?;
            }
        }

        // Long-name records go last part first, just before the short record.
        for (i, &slot) in slots.iter().take(parts).enumerate() {
            let seq = parts - i;
            let mut r = [0u8; RECORD];
            r[0] = seq as u8 | if i == 0 { 0x40 } else { 0 };
            r[11] = ATTR_LONG;
            r[13] = checksum(&short);
            for (j, &o) in LONG_AT.iter().enumerate() {
                let k = (seq - 1) * 13 + j;
                let unit = match long.get(k) {
                    Some(&u) => u,
                    None if k == long.len() => 0,
                    None => 0xffff,
                };
                put16(&mut r, o, unit);
            }
            self.set_record(slot, &r)?;
        }
        self.set_record(slots[parts], &record)?;
        Ok(slots[parts].node())
    }

    fn unlink(&mut self, dir: u64, name: &[u8]) -> Result<()> {
        let f = self.find(dir, name)?;
        if f.name == "." || f.name == ".." {
            return Err(FsError::BadName);
        }
        if f.is_dir() && !self.entries(f.node())?.is_empty() {
            return Err(FsError::NotEmpty);
        }
        for &slot in &f.slots {
            let mut r = self.record(slot)?;
            r[0] = DELETED;
            self.set_record(slot, &r)?;
        }
        self.release(f.cluster())
    }

    fn relink(&mut self, from_dir: u64, from: &[u8], to_dir: u64, to: &[u8]) -> Result<u64> {
        let old = self.find(from_dir, from)?;
        let was = self.record(Slot::of(old.node()))?;
        let node = self.make(to_dir, to, false)?;
        // Everything but the name: attributes, times, first cluster and size.
        let mut new = self.record(Slot::of(node))?;
        new[11] = was[11];
        new[13..].copy_from_slice(&was[13..]);
        self.set_record(Slot::of(node), &new)?;
        // The old name goes last, so a power cut never loses the file.
        for &slot in &old.slots {
            let mut r = self.record(slot)?;
            r[0] = DELETED;
            self.set_record(slot, &r)?;
        }
        Ok(node)
    }

    fn length(&mut self, node: u64) -> Result<u64> {
        Ok(u64::from(get32(&self.file_record(node)?, 28)))
    }

    fn read_at(&mut self, node: u64, off: u64, out: &mut [u8]) -> Result<usize> {
        let r = self.file_record(node)?;
        let size = u64::from(get32(&r, 28));
        let len = size.saturating_sub(off).min(out.len() as u64) as usize;
        if len > 0 {
            let chain = self.chain(first_cluster(&r))?;
            self.transfer(&chain, off, &mut out[..len], false)?;
        }
        Ok(len)
    }

    fn write_at(&mut self, node: u64, off: u64, data: &[u8]) -> Result<usize> {
        let mut r = self.file_record(node)?;
        let end = off.checked_add(data.len() as u64).ok_or(FsError::TooBig)?;
        if end > u64::from(u32::MAX) {
            return Err(FsError::TooBig);
        }
        if data.is_empty() {
            return Ok(0);
        }
        let size = u64::from(get32(&r, 28));
        let mut chain = self.chain(first_cluster(&r))?;
        let need = end.div_ceil(self.cluster_bytes()) as usize;
        let had = chain.len();
        while chain.len() < need {
            match self.grow(chain.last().copied()) {
                Ok(c) => chain.push(c),
                Err(e) => {
                    // Give back what was added, so the file is as it was.
                    if let Some(&first_new) = chain.get(had) {
                        if had > 0 {
                            self.fat_set(chain[had - 1], MASK)?;
                        }
                        self.release(first_new)?;
                    }
                    return Err(e);
                }
            }
        }
        if had == 0 {
            set_cluster(&mut r, chain[0]);
        }
        // Written back with the new size below.
        let (date, clock) = stamp();
        put16(&mut r, 22, clock);
        put16(&mut r, 24, date);
        // There are no holes: fill any gap after the old end with zeros.
        let mut at = size;
        let mut zeros = [0u8; SECTOR];
        while at < off {
            let n = (off - at).min(SECTOR as u64) as usize;
            self.transfer(&chain, at, &mut zeros[..n], true)?;
            at += n as u64;
        }
        let mut done = 0;
        let mut piece = [0u8; SECTOR];
        while done < data.len() {
            let n = (data.len() - done).min(SECTOR);
            piece[..n].copy_from_slice(&data[done..done + n]);
            self.transfer(&chain, off + done as u64, &mut piece[..n], true)?;
            done += n;
        }
        put32(&mut r, 28, size.max(end) as u32);
        r[11] |= ATTR_ARCHIVE;
        self.set_record(Slot::of(node), &r)?;
        Ok(data.len())
    }

    fn empty(&mut self, node: u64) -> Result<()> {
        let mut r = self.file_record(node)?;
        let first = first_cluster(&r);
        set_cluster(&mut r, 0);
        put32(&mut r, 28, 0);
        self.set_record(Slot::of(node), &r)?;
        self.release(first)
    }

    fn free(&mut self) -> Result<u64> {
        let free = match self.free_hint {
            Some(f) => f,
            None => {
                let mut free = 0;
                for c in 2..self.clusters + 2 {
                    free += u32::from(self.fat_get(c)? == 0);
                }
                self.free_hint = Some(free);
                free
            }
        };
        Ok(u64::from(free) * self.cluster_bytes())
    }

    fn sync(&mut self) -> Result<()> {
        Ok(self.disk.flush()?)
    }
}
