//! ext2: read and write. Volumes with features that change the on-disk layout (such as
//! ext4 extents) are refused; unknown features that are safe to read are mounted
//! read-only.
use crate::{Directories, Entry, FsError, Result, get16, get32, put16, put32};
use alloc::vec;
use alloc::vec::Vec;
use nebula_drivers::storage::{BlockDevice, SECTOR};

const MAGIC: u16 = 0xef53;
const ROOT: u32 = 2;
const DIRECT: u64 = 12;
const INCOMPAT_FILETYPE: u32 = 0x2;
const RO_SPARSE_SUPER: u32 = 0x1;
const RO_LARGE_FILE: u32 = 0x2;
const INDEX_FL: u32 = 0x1000;
const S_IFMT: u16 = 0xf000;
const S_IFREG: u16 = 0x8000;
const S_IFDIR: u16 = 0x4000;

/// Whether the two sectors at byte 1024 are an ext2 superblock.
pub fn is_ext2(superblock: &[u8; SECTOR]) -> bool {
    get16(superblock, 56) == MAGIC
}

struct Inode {
    /// The first 128 bytes, which is all that ext2 defines.
    raw: [u8; 128],
}

impl Inode {
    fn mode(&self) -> u16 {
        get16(&self.raw, 0)
    }
    fn is_dir(&self) -> bool {
        self.mode() & S_IFMT == S_IFDIR
    }
    fn is_file(&self) -> bool {
        self.mode() & S_IFMT == S_IFREG
    }
    fn size(&self) -> u64 {
        let high = if self.is_file() {
            u64::from(get32(&self.raw, 108)) << 32
        } else {
            0
        };
        high | u64::from(get32(&self.raw, 4))
    }
    fn set_size(&mut self, size: u64) {
        put32(&mut self.raw, 4, size as u32);
        if self.is_file() {
            put32(&mut self.raw, 108, (size >> 32) as u32);
        }
    }
    fn links(&self) -> u16 {
        get16(&self.raw, 26)
    }
    fn set_links(&mut self, n: u16) {
        put16(&mut self.raw, 26, n);
    }
    /// Count of 512-byte sectors the inode holds.
    fn add_sectors(&mut self, n: i64) {
        let v = i64::from(get32(&self.raw, 28)) + n;
        put32(&mut self.raw, 28, v.max(0) as u32);
    }
    fn block(&self, i: usize) -> u32 {
        get32(&self.raw, 40 + i * 4)
    }
    fn set_block(&mut self, i: usize, v: u32) {
        put32(&mut self.raw, 40 + i * 4, v);
    }
    fn touch(&mut self) {
        put32(&mut self.raw, 12, crate::now());
        put32(&mut self.raw, 16, crate::now());
    }
}

/// One record in a directory block.
struct Dirent {
    at: usize,
    inode: u32,
    length: usize,
    name_length: usize,
}

fn records(b: &[u8]) -> Result<Vec<Dirent>> {
    let mut list = Vec::new();
    let mut at = 0;
    while at < b.len() {
        if at + 8 > b.len() {
            return Err(FsError::Corrupt);
        }
        let length = get16(b, at + 4) as usize;
        let name_length = b[at + 6] as usize;
        if length < 8 + name_length || !length.is_multiple_of(4) || at + length > b.len() {
            return Err(FsError::Corrupt);
        }
        list.push(Dirent {
            at,
            inode: get32(b, at),
            length,
            name_length,
        });
        at += length;
    }
    Ok(list)
}

/// Space a record with a name of `n` bytes needs.
fn needed(n: usize) -> usize {
    (8 + n).next_multiple_of(4)
}

pub struct Ext2<D> {
    pub disk: D,
    block_size: usize,
    blocks: u32,
    inodes: u32,
    first_data: u32,
    blocks_per_group: u32,
    inodes_per_group: u32,
    inode_size: usize,
    first_inode: u32,
    groups: u32,
    filetype: bool,
    pub read_only: bool,
}

/// Which of the two bitmaps of a group.
#[derive(Clone, Copy, PartialEq)]
enum Map {
    Blocks,
    Inodes,
}

impl<D: BlockDevice> Ext2<D> {
    /// Returns the disk back on failure.
    pub fn mount(mut disk: D) -> core::result::Result<Self, (FsError, D)> {
        let mut sb = [0u8; SECTOR];
        if disk.read(2, &mut sb).is_err() {
            return Err((FsError::Io, disk));
        }
        if !is_ext2(&sb) {
            return Err((FsError::NotFormatted, disk));
        }
        let revision = get32(&sb, 76);
        let (compat_ro, incompat) = if revision == 0 {
            (0, 0)
        } else {
            (get32(&sb, 100), get32(&sb, 96))
        };
        if incompat & !INCOMPAT_FILETYPE != 0 {
            return Err((FsError::Unsupported, disk));
        }
        let log = get32(&sb, 24);
        if log > 2 {
            return Err((FsError::Unsupported, disk));
        }
        let block_size = 1024usize << log;
        let (inodes, blocks) = (get32(&sb, 0), get32(&sb, 4));
        let first_data = get32(&sb, 20);
        let (blocks_per_group, inodes_per_group) = (get32(&sb, 32), get32(&sb, 40));
        let inode_size = if revision == 0 {
            128
        } else {
            get16(&sb, 88) as usize
        };
        let bits = block_size as u32 * 8;
        let sane = inodes >= ROOT
            && blocks > first_data
            && first_data == u32::from(block_size == 1024)
            && (8..=bits).contains(&blocks_per_group)
            && (8..=bits).contains(&inodes_per_group)
            && inode_size >= 128
            && inode_size <= block_size
            && inode_size.is_power_of_two()
            && u64::from(blocks) * (block_size / SECTOR) as u64 <= disk.sectors();
        if !sane {
            return Err((FsError::Corrupt, disk));
        }
        let groups = (blocks - first_data).div_ceil(blocks_per_group);
        if inodes > groups.saturating_mul(inodes_per_group) {
            return Err((FsError::Corrupt, disk));
        }
        Ok(Ext2 {
            disk,
            block_size,
            blocks,
            inodes,
            first_data,
            blocks_per_group,
            inodes_per_group,
            inode_size,
            // Never hand out a reserved inode, whatever the disk says.
            first_inode: if revision == 0 {
                11
            } else {
                get32(&sb, 84).max(11)
            },
            groups,
            filetype: incompat & INCOMPAT_FILETYPE != 0,
            read_only: compat_ro & !(RO_SPARSE_SUPER | RO_LARGE_FILE) != 0,
        })
    }

    fn writable(&self) -> Result<()> {
        if self.read_only {
            return Err(FsError::ReadOnly);
        }
        Ok(())
    }

    fn sector_of(&self, block: u32) -> Result<u64> {
        if block >= self.blocks {
            return Err(FsError::Corrupt);
        }
        Ok(u64::from(block) * (self.block_size / SECTOR) as u64)
    }

    fn get_block(&mut self, block: u32) -> Result<Vec<u8>> {
        let at = self.sector_of(block)?;
        let mut data = vec![0u8; self.block_size];
        for (i, chunk) in data.chunks_exact_mut(SECTOR).enumerate() {
            let mut s = [0u8; SECTOR];
            self.disk.read(at + i as u64, &mut s)?;
            chunk.copy_from_slice(&s);
        }
        Ok(data)
    }

    fn put_block(&mut self, block: u32, data: &[u8]) -> Result<()> {
        let at = self.sector_of(block)?;
        for (i, chunk) in data.chunks_exact(SECTOR).enumerate() {
            let mut s = [0u8; SECTOR];
            s.copy_from_slice(chunk);
            self.disk.write(at + i as u64, &s)?;
        }
        Ok(())
    }

    /// Change bytes of the superblock or a group descriptor at byte `at`.
    fn patch(&mut self, at: u64, change: impl FnOnce(&mut [u8])) -> Result<()> {
        let sector = at / SECTOR as u64;
        let mut s = [0u8; SECTOR];
        self.disk.read(sector, &mut s)?;
        change(&mut s[at as usize % SECTOR..]);
        Ok(self.disk.write(sector, &s)?)
    }

    fn descriptor_at(&self, group: u32) -> u64 {
        u64::from(self.first_data + 1) * self.block_size as u64 + u64::from(group) * 32
    }

    fn descriptor(&mut self, group: u32) -> Result<[u8; 32]> {
        let at = self.descriptor_at(group);
        let mut s = [0u8; SECTOR];
        self.disk.read(at / SECTOR as u64, &mut s)?;
        let mut d = [0u8; 32];
        d.copy_from_slice(&s[at as usize % SECTOR..][..32]);
        Ok(d)
    }

    /// Add to the free counts in the group descriptor and the superblock.
    fn count(&mut self, map: Map, group: u32, delta: i32, directories: i32) -> Result<()> {
        let at = self.descriptor_at(group);
        let (in_group, in_super) = match map {
            Map::Blocks => (12, 12),
            Map::Inodes => (14, 16),
        };
        self.patch(at, |d| {
            let v = i32::from(get16(d, in_group)) + delta;
            put16(d, in_group, v as u16);
            let used = i32::from(get16(d, 16)) + directories;
            put16(d, 16, used as u16);
        })?;
        self.patch(1024, |s| {
            let v = get32(s, in_super).wrapping_add_signed(delta);
            put32(s, in_super, v);
        })
    }

    /// Entries covered by group `group` in a bitmap.
    fn in_group(&self, map: Map, group: u32) -> u32 {
        match map {
            Map::Blocks => (self.blocks - self.first_data - group * self.blocks_per_group)
                .min(self.blocks_per_group),
            Map::Inodes => self
                .inodes
                .saturating_sub(group * self.inodes_per_group)
                .min(self.inodes_per_group),
        }
    }

    /// Set the first clear bit of a bitmap; returns the block or inode number.
    fn take(&mut self, map: Map, prefer: u32, directory: bool) -> Result<u32> {
        for i in 0..self.groups {
            let g = (prefer + i) % self.groups;
            let d = self.descriptor(g)?;
            let block = get32(&d, if map == Map::Blocks { 0 } else { 4 });
            let mut bits = self.get_block(block)?;
            for n in 0..self.in_group(map, g) as usize {
                let number = match map {
                    Map::Blocks => self.first_data + g * self.blocks_per_group + n as u32,
                    Map::Inodes => g * self.inodes_per_group + n as u32 + 1,
                };
                if bits[n / 8] & (1 << (n % 8)) != 0
                    || (map == Map::Inodes && number < self.first_inode)
                {
                    continue;
                }
                bits[n / 8] |= 1 << (n % 8);
                self.put_block(block, &bits)?;
                self.count(map, g, -1, i32::from(directory))?;
                return Ok(number);
            }
        }
        Err(FsError::NoSpace)
    }

    fn give(&mut self, map: Map, number: u32, directory: bool) -> Result<()> {
        let (zero_based, per) = match map {
            Map::Blocks => {
                if number <= self.first_data || number >= self.blocks {
                    return Err(FsError::Corrupt);
                }
                (number - self.first_data, self.blocks_per_group)
            }
            Map::Inodes => {
                if number < self.first_inode || number > self.inodes {
                    return Err(FsError::Corrupt);
                }
                (number - 1, self.inodes_per_group)
            }
        };
        let (g, n) = (zero_based / per, (zero_based % per) as usize);
        let d = self.descriptor(g)?;
        let block = get32(&d, if map == Map::Blocks { 0 } else { 4 });
        let mut bits = self.get_block(block)?;
        if bits[n / 8] & (1 << (n % 8)) == 0 {
            return Err(FsError::Corrupt);
        }
        bits[n / 8] &= !(1 << (n % 8));
        self.put_block(block, &bits)?;
        self.count(map, g, 1, -i32::from(directory))
    }

    /// The byte position of inode `n` on the disk.
    fn inode_at(&mut self, n: u32) -> Result<u64> {
        if n == 0 || n > self.inodes {
            return Err(FsError::NotFound);
        }
        let g = (n - 1) / self.inodes_per_group;
        let index = u64::from((n - 1) % self.inodes_per_group);
        let table = get32(&self.descriptor(g)?, 8);
        self.sector_of(table)?;
        Ok(u64::from(table) * self.block_size as u64 + index * self.inode_size as u64)
    }

    fn inode(&mut self, n: u32) -> Result<Inode> {
        let at = self.inode_at(n)?;
        let mut s = [0u8; SECTOR];
        self.disk.read(at / SECTOR as u64, &mut s)?;
        let mut raw = [0u8; 128];
        raw.copy_from_slice(&s[at as usize % SECTOR..][..128]);
        Ok(Inode { raw })
    }

    fn set_inode(&mut self, n: u32, inode: &Inode) -> Result<()> {
        let at = self.inode_at(n)?;
        self.patch(at, |b| b[..128].copy_from_slice(&inode.raw))
    }

    fn allocate_block(&mut self, inode: &mut Inode, group: u32) -> Result<u32> {
        let b = self.take(Map::Blocks, group, false)?;
        self.put_block(b, &vec![0; self.block_size])?;
        inode.add_sectors((self.block_size / SECTOR) as i64);
        Ok(b)
    }

    /// The disk block holding file block `index` (0 = a hole).
    fn map(&mut self, inode: &mut Inode, index: u64, alloc: bool, group: u32) -> Result<u32> {
        let per = self.block_size as u64 / 4;
        // Which top-level pointer, and how many levels of indirect blocks below it.
        let (slot, depth, mut rest) = if index < DIRECT {
            (index as usize, 0, 0)
        } else if index - DIRECT < per {
            (12, 1, index - DIRECT)
        } else if index - DIRECT - per < per * per {
            (13, 2, index - DIRECT - per)
        } else if index - DIRECT - per - per * per < per * per * per {
            (14, 3, index - DIRECT - per - per * per)
        } else {
            return Err(FsError::TooBig);
        };
        let mut block = inode.block(slot);
        if block == 0 {
            if !alloc {
                return Ok(0);
            }
            block = self.allocate_block(inode, group)?;
            inode.set_block(slot, block);
        }
        for level in (0..depth).rev() {
            let span = per.pow(level);
            let entry = (rest / span) as usize;
            rest %= span;
            let mut table = self.get_block(block)?;
            let mut next = get32(&table, entry * 4);
            if next == 0 {
                if !alloc {
                    return Ok(0);
                }
                next = self.allocate_block(inode, group)?;
                put32(&mut table, entry * 4, next);
                self.put_block(block, &table)?;
            }
            block = next;
        }
        Ok(block)
    }

    fn free_tree(&mut self, block: u32, depth: u32) -> Result<()> {
        if block == 0 {
            return Ok(());
        }
        if depth > 0 {
            let table = self.get_block(block)?;
            for entry in table.chunks_exact(4) {
                self.free_tree(get32(entry, 0), depth - 1)?;
            }
        }
        self.give(Map::Blocks, block, false)
    }

    /// Release all of an inode's data.
    fn free_data(&mut self, inode: &mut Inode) -> Result<()> {
        for i in 0..15 {
            self.free_tree(inode.block(i), (i as u32).saturating_sub(11))?;
            inode.set_block(i, 0);
        }
        // Only an extended attribute block may be left.
        let attributes = u32::from(get32(&inode.raw, 104) != 0);
        put32(
            &mut inode.raw,
            28,
            attributes * (self.block_size / SECTOR) as u32,
        );
        inode.set_size(0);
        Ok(())
    }

    /// Drop the inode's extended attribute block, which may be shared.
    fn free_attributes(&mut self, inode: &mut Inode) -> Result<()> {
        let block = get32(&inode.raw, 104);
        if block == 0 {
            return Ok(());
        }
        let mut data = self.get_block(block)?;
        let refs = get32(&data, 4);
        if refs > 1 {
            put32(&mut data, 4, refs - 1);
            self.put_block(block, &data)?;
        } else {
            self.give(Map::Blocks, block, false)?;
        }
        put32(&mut inode.raw, 104, 0);
        put32(&mut inode.raw, 28, 0);
        Ok(())
    }

    fn directory(&mut self, n: u64) -> Result<Inode> {
        let inode = self.inode(u32::try_from(n).map_err(|_| FsError::NotFound)?)?;
        if !inode.is_dir() {
            return Err(FsError::NotDirectory);
        }
        Ok(inode)
    }

    fn file(&mut self, n: u64) -> Result<Inode> {
        let inode = self.inode(u32::try_from(n).map_err(|_| FsError::NotFound)?)?;
        if inode.is_dir() {
            return Err(FsError::IsDirectory);
        }
        if inode.links() == 0 {
            return Err(FsError::NotFound);
        }
        if !inode.is_file() {
            return Err(FsError::Unsupported);
        }
        Ok(inode)
    }

    /// The disk blocks of a directory, in order.
    fn directory_blocks(&mut self, inode: &mut Inode) -> Result<Vec<u32>> {
        let count = inode.size() / self.block_size as u64;
        if count > u64::from(self.blocks) {
            return Err(FsError::Corrupt);
        }
        let mut list = Vec::new();
        for i in 0..count {
            match self.map(inode, i, false, 0)? {
                0 => return Err(FsError::Corrupt),
                b => list.push(b),
            }
        }
        Ok(list)
    }

    /// The inode a directory records for `name`, whatever kind of thing it is.
    fn named(&mut self, dir: u64, name: &[u8]) -> Result<Option<u32>> {
        let mut inode = self.directory(dir)?;
        for block in self.directory_blocks(&mut inode)? {
            let b = self.get_block(block)?;
            for r in records(&b)? {
                if r.inode != 0 && &b[r.at + 8..r.at + 8 + r.name_length] == name {
                    return Ok(Some(r.inode));
                }
            }
        }
        Ok(None)
    }

    /// Whether a directory holds nothing but "." and "..", hidden kinds included.
    fn is_empty(&mut self, dir: u64) -> Result<bool> {
        let mut inode = self.directory(dir)?;
        for block in self.directory_blocks(&mut inode)? {
            let b = self.get_block(block)?;
            for r in records(&b)? {
                let name = &b[r.at + 8..r.at + 8 + r.name_length];
                if r.inode != 0 && name != b"." && name != b".." {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }

    fn file_type(&self, directory: bool) -> u8 {
        match (self.filetype, directory) {
            (false, _) => 0,
            (true, true) => 2,
            (true, false) => 1,
        }
    }

    fn write_record(b: &mut [u8], at: usize, inode: u32, length: usize, kind: u8, name: &[u8]) {
        put32(b, at, inode);
        put16(b, at + 4, length as u16);
        b[at + 6] = name.len() as u8;
        b[at + 7] = kind;
        b[at + 8..at + 8 + name.len()].copy_from_slice(name);
    }

    /// Put a name into a directory, using free space or adding a block.
    fn link(&mut self, dir: u32, name: &[u8], target: u32, directory: bool) -> Result<()> {
        let mut inode = self.directory(u64::from(dir))?;
        let kind = self.file_type(directory);
        let want = needed(name.len());
        // The hash index is not maintained, so the directory is a plain list from now on.
        let flags = get32(&inode.raw, 32) & !INDEX_FL;
        put32(&mut inode.raw, 32, flags);
        inode.touch();
        for block in self.directory_blocks(&mut inode)? {
            let mut b = self.get_block(block)?;
            for r in records(&b)? {
                let used = if r.inode == 0 {
                    0
                } else {
                    needed(r.name_length)
                };
                if r.length - used < want {
                    continue;
                }
                if used > 0 {
                    put16(&mut b, r.at + 4, used as u16);
                }
                Self::write_record(&mut b, r.at + used, target, r.length - used, kind, name);
                self.put_block(block, &b)?;
                return self.set_inode(dir, &inode);
            }
        }
        let index = inode.size() / self.block_size as u64;
        let group = (dir - 1) / self.inodes_per_group;
        let block = match self.map(&mut inode, index, true, group) {
            Ok(b) => b,
            Err(e) => {
                // Keep any indirect block that was allocated accounted for.
                self.set_inode(dir, &inode)?;
                return Err(e);
            }
        };
        let mut b = vec![0u8; self.block_size];
        Self::write_record(&mut b, 0, target, self.block_size, kind, name);
        self.put_block(block, &b)?;
        inode.set_size((index + 1) * self.block_size as u64);
        self.set_inode(dir, &inode)
    }

    fn unname(&mut self, dir: u32, name: &[u8]) -> Result<()> {
        let mut inode = self.directory(u64::from(dir))?;
        for block in self.directory_blocks(&mut inode)? {
            let mut b = self.get_block(block)?;
            let mut previous: Option<usize> = None;
            for r in records(&b)? {
                if r.inode != 0 && &b[r.at + 8..r.at + 8 + r.name_length] == name {
                    match previous {
                        Some(p) => {
                            let joined = get16(&b, p + 4) as usize + r.length;
                            put16(&mut b, p + 4, joined as u16);
                        }
                        None => put32(&mut b, r.at, 0),
                    }
                    self.put_block(block, &b)?;
                    inode.touch();
                    let flags = get32(&inode.raw, 32) & !INDEX_FL;
                    put32(&mut inode.raw, 32, flags);
                    return self.set_inode(dir, &inode);
                }
                previous = Some(r.at);
            }
        }
        Err(FsError::NotFound)
    }
}

impl<D: BlockDevice> Directories for Ext2<D> {
    fn root(&self) -> u64 {
        u64::from(ROOT)
    }

    fn entries(&mut self, dir: u64) -> Result<Vec<Entry>> {
        let mut inode = self.directory(dir)?;
        let mut list = Vec::new();
        for block in self.directory_blocks(&mut inode)? {
            let b = self.get_block(block)?;
            for r in records(&b)? {
                let name = &b[r.at + 8..r.at + 8 + r.name_length];
                if r.inode == 0 || name == b"." || name == b".." {
                    continue;
                }
                let target = self.inode(r.inode)?;
                // Links, devices and the like are not shown.
                if target.is_dir() || target.is_file() {
                    list.push(Entry {
                        name: name.to_vec(),
                        node: u64::from(r.inode),
                        directory: target.is_dir(),
                    });
                }
            }
        }
        Ok(list)
    }

    fn child(&mut self, dir: u64, name: &[u8]) -> Result<Entry> {
        let n = self.named(dir, name)?.ok_or(FsError::NotFound)?;
        let target = self.inode(n)?;
        if !target.is_dir() && !target.is_file() {
            return Err(FsError::NotFound);
        }
        Ok(Entry {
            name: name.to_vec(),
            node: u64::from(n),
            directory: target.is_dir(),
        })
    }

    fn make(&mut self, dir: u64, name: &[u8], directory: bool) -> Result<u64> {
        self.writable()?;
        if name.len() > 255 || name.contains(&0) || name.contains(&b'/') {
            return Err(FsError::BadName);
        }
        // The name may belong to something `entries` does not show.
        if self.named(dir, name)?.is_some() {
            return Err(FsError::Exists);
        }
        let dir = dir as u32;
        let group = (dir - 1) / self.inodes_per_group;
        let n = self.take(Map::Inodes, group, directory)?;
        let mut inode = Inode { raw: [0; 128] };
        put16(
            &mut inode.raw,
            0,
            if directory {
                S_IFDIR | 0o755
            } else {
                S_IFREG | 0o644
            },
        );
        for o in [8, 12, 16] {
            put32(&mut inode.raw, o, crate::now());
        }
        inode.set_links(if directory { 2 } else { 1 });
        // The whole on-disk inode, which may be larger than what is used here.
        let at = self.inode_at(n)?;
        for i in 0..self.inode_size / 128 {
            self.patch(at + i as u64 * 128, |b| b[..128].fill(0))?;
        }
        let result = (|| {
            if directory {
                let block = self.map(&mut inode, 0, true, group)?;
                let mut b = vec![0u8; self.block_size];
                let kind = self.file_type(true);
                Self::write_record(&mut b, 0, n, 12, kind, b".");
                Self::write_record(&mut b, 12, dir, self.block_size - 12, kind, b"..");
                self.put_block(block, &b)?;
                inode.set_size(self.block_size as u64);
            }
            self.set_inode(n, &inode)?;
            self.link(dir, name, n, directory)
        })();
        if let Err(e) = result {
            self.free_data(&mut inode)?;
            inode.set_links(0);
            put32(&mut inode.raw, 20, crate::now());
            self.set_inode(n, &inode)?;
            self.give(Map::Inodes, n, directory)?;
            return Err(e);
        }
        if directory {
            let mut parent = self.directory(u64::from(dir))?;
            parent.set_links(parent.links() + 1);
            self.set_inode(dir, &parent)?;
        }
        Ok(u64::from(n))
    }

    fn unlink(&mut self, dir: u64, name: &[u8]) -> Result<()> {
        self.writable()?;
        let entry = self.child(dir, name)?;
        let n = entry.node as u32;
        if n < self.first_inode {
            return Err(FsError::Unsupported);
        }
        if entry.directory && !self.is_empty(entry.node)? {
            return Err(FsError::NotEmpty);
        }
        self.unname(dir as u32, name)?;
        let mut inode = self.inode(n)?;
        if !entry.directory && inode.links() > 1 {
            inode.set_links(inode.links() - 1);
            return self.set_inode(n, &inode);
        }
        self.free_data(&mut inode)?;
        self.free_attributes(&mut inode)?;
        inode.set_links(0);
        put32(&mut inode.raw, 20, crate::now()); // deletion time
        self.set_inode(n, &inode)?;
        self.give(Map::Inodes, n, entry.directory)?;
        if entry.directory {
            let mut parent = self.directory(dir)?;
            parent.set_links(parent.links().saturating_sub(1));
            self.set_inode(dir as u32, &parent)?;
        }
        Ok(())
    }

    fn relink(&mut self, from_dir: u64, from: &[u8], to_dir: u64, to: &[u8]) -> Result<u64> {
        self.writable()?;
        if to.len() > 255 || to.contains(&0) {
            return Err(FsError::BadName);
        }
        let n = self.child(from_dir, from)?.node as u32;
        if self.named(to_dir, to)?.is_some() {
            return Err(FsError::Exists);
        }
        // Both names exist for a moment, and the link count says so, so that a power
        // cut never loses the file.
        let mut inode = self.inode(n)?;
        let links = inode.links();
        inode.set_links(links + 1);
        self.set_inode(n, &inode)?;
        if let Err(e) = self.link(to_dir as u32, to, n, false) {
            inode.set_links(links);
            self.set_inode(n, &inode)?;
            return Err(e);
        }
        self.unname(from_dir as u32, from)?;
        inode.set_links(links);
        self.set_inode(n, &inode)?;
        Ok(u64::from(n))
    }

    fn length(&mut self, node: u64) -> Result<u64> {
        Ok(self.file(node)?.size())
    }

    fn read_at(&mut self, node: u64, off: u64, out: &mut [u8]) -> Result<usize> {
        let mut inode = self.file(node)?;
        let len = inode.size().saturating_sub(off).min(out.len() as u64) as usize;
        let mut done = 0;
        while done < len {
            let pos = off + done as u64;
            let o = (pos % self.block_size as u64) as usize;
            let n = (self.block_size - o).min(len - done);
            match self.map(&mut inode, pos / self.block_size as u64, false, 0)? {
                0 => out[done..done + n].fill(0),
                b => {
                    let data = self.get_block(b)?;
                    out[done..done + n].copy_from_slice(&data[o..o + n]);
                }
            }
            done += n;
        }
        Ok(len)
    }

    fn write_at(&mut self, node: u64, off: u64, data: &[u8]) -> Result<usize> {
        self.writable()?;
        let mut inode = self.file(node)?;
        let end = off.checked_add(data.len() as u64).ok_or(FsError::TooBig)?;
        // Larger files would need the large_file feature to be switched on.
        if end > 0x7fff_ffff {
            return Err(FsError::TooBig);
        }
        if data.is_empty() {
            return Ok(0);
        }
        let group = (node as u32 - 1) / self.inodes_per_group;
        let mut done = 0;
        let mut result = Ok(data.len());
        while done < data.len() {
            let pos = off + done as u64;
            let o = (pos % self.block_size as u64) as usize;
            let n = (self.block_size - o).min(data.len() - done);
            let written = self
                .map(&mut inode, pos / self.block_size as u64, true, group)
                .and_then(|b| {
                    let mut block = if n == self.block_size {
                        vec![0; n]
                    } else {
                        self.get_block(b)?
                    };
                    block[o..o + n].copy_from_slice(&data[done..done + n]);
                    self.put_block(b, &block)
                });
            if let Err(e) = written {
                result = Err(e);
                break;
            }
            done += n;
        }
        if done > 0 {
            inode.set_size(inode.size().max(off + done as u64));
        }
        inode.touch();
        // Stored even on failure so that allocated blocks stay accounted for.
        self.set_inode(node as u32, &inode)?;
        result
    }

    fn empty(&mut self, node: u64) -> Result<()> {
        self.writable()?;
        let mut inode = self.file(node)?;
        self.free_data(&mut inode)?;
        inode.touch();
        self.set_inode(node as u32, &inode)
    }

    fn free(&mut self) -> Result<u64> {
        let mut s = [0u8; SECTOR];
        self.disk.read(2, &mut s)?;
        Ok(u64::from(get32(&s, 12).saturating_sub(get32(&s, 8))) * self.block_size as u64)
    }

    fn sync(&mut self) -> Result<()> {
        Ok(self.disk.flush()?)
    }
}
