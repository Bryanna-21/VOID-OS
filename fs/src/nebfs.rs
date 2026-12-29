//! NebFS: a small persistent filesystem. One flat directory (names may contain '/'),
//! 512-byte blocks, fixed inode table, block bitmap.
//!
//! Layout: superblock | bitmap | inode table | data.
//! Ordering keeps a power cut from making two files share a block (a block is marked used
//! before it is referenced, and unreferenced before it is freed). There is no journal: a
//! cut can leak blocks or leave a file partly written.
use crate::{FileSystem, FsError, NAME_MAX, get32, put32};
use nebula_drivers::storage::{BlockDevice, SECTOR};

pub const BLOCK: usize = SECTOR;
const MAGIC: u32 = 0x4e42_4653; // "NBFS"
const INODE: usize = 128;
const PER_BLOCK: usize = BLOCK / INODE;
const DIRECT: usize = 12;
const PTRS: usize = BLOCK / 4;
pub const MAX_FILE: u64 = ((DIRECT + PTRS + PTRS * PTRS) * BLOCK) as u64;

/// Whether `sector` 0 is that of a NebFS volume.
pub fn is_nebfs(sector: &[u8; BLOCK]) -> bool {
    get32(sector, 0) == MAGIC
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct File {
    pub inode: u32,
    pub generation: u32,
}

#[derive(Clone, Copy)]
struct Node {
    name: [u8; NAME_MAX],
    name_len: u32, // 0 = free slot
    generation: u32,
    size: u32,
    direct: [u32; DIRECT],
    single: u32,
    double: u32,
}

impl Node {
    fn load(b: &[u8]) -> Node {
        let mut n = Node {
            name: [0; NAME_MAX],
            name_len: get32(b, 56),
            generation: get32(b, 60),
            size: get32(b, 64),
            direct: [0; DIRECT],
            single: get32(b, 116),
            double: get32(b, 120),
        };
        n.name.copy_from_slice(&b[..NAME_MAX]);
        for (i, d) in n.direct.iter_mut().enumerate() {
            *d = get32(b, 68 + i * 4);
        }
        n
    }
    fn store(&self, b: &mut [u8]) {
        b[..NAME_MAX].copy_from_slice(&self.name);
        put32(b, 56, self.name_len);
        put32(b, 60, self.generation);
        put32(b, 64, self.size);
        for (i, d) in self.direct.iter().enumerate() {
            put32(b, 68 + i * 4, *d);
        }
        put32(b, 116, self.single);
        put32(b, 120, self.double);
    }
    fn name(&self) -> &[u8] {
        &self.name[..(self.name_len as usize).min(NAME_MAX)]
    }
}

pub struct Fs<D: BlockDevice> {
    pub disk: D,
    total: u32,
    inodes: u32,
    bitmap_at: u32,
    table_at: u32,
    data_at: u32,
}

impl<D: BlockDevice> Fs<D> {
    fn layout(disk: D, total: u32, inodes: u32) -> Result<Self, FsError> {
        let bitmap = total.div_ceil((BLOCK * 8) as u32);
        let table = inodes.div_ceil(PER_BLOCK as u32);
        let data_at = 1 + bitmap + table;
        if inodes == 0 || inodes > 4096 || data_at >= total {
            return Err(FsError::NoSpace);
        }
        Ok(Fs {
            disk,
            total,
            inodes,
            bitmap_at: 1,
            table_at: 1 + bitmap,
            data_at,
        })
    }

    pub fn format(disk: D, inodes: u32) -> Result<Self, FsError> {
        let total = disk.sectors().min(1 << 22) as u32;
        let mut fs = Self::layout(disk, total, inodes)?;
        let zero = [0u8; BLOCK];
        // Invalidate first so an interrupted format is never mounted.
        for n in 0..fs.data_at {
            fs.disk.write(u64::from(n), &zero)?;
        }
        for b in 0..fs.data_at {
            fs.mark(b, true)?;
        }
        let mut sb = [0u8; BLOCK];
        put32(&mut sb, 0, MAGIC);
        put32(&mut sb, 4, total);
        put32(&mut sb, 8, inodes);
        fs.disk.write(0, &sb)?;
        Ok(fs)
    }

    /// Returns the disk back on failure so that the caller can decide to format it.
    pub fn mount(mut disk: D) -> Result<Self, (FsError, D)> {
        let mut sb = [0u8; BLOCK];
        if disk.read(0, &mut sb).is_err() {
            return Err((FsError::Io, disk));
        }
        if get32(&sb, 0) != MAGIC {
            return Err((FsError::NotFormatted, disk));
        }
        let (total, inodes) = (get32(&sb, 4), get32(&sb, 8));
        if u64::from(total) > disk.sectors()
            || inodes == 0
            || inodes > 4096
            || 1 + total.div_ceil(4096) + inodes.div_ceil(PER_BLOCK as u32) >= total
        {
            return Err((FsError::Corrupt, disk));
        }
        let bitmap = total.div_ceil((BLOCK * 8) as u32);
        Ok(Fs {
            disk,
            total,
            inodes,
            bitmap_at: 1,
            table_at: 1 + bitmap,
            data_at: 1 + bitmap + inodes.div_ceil(PER_BLOCK as u32),
        })
    }

    fn mark(&mut self, block: u32, used: bool) -> Result<(), FsError> {
        let at = self.bitmap_at + block / (BLOCK as u32 * 8);
        let bit = block as usize % (BLOCK * 8);
        let mut b = [0u8; BLOCK];
        self.disk.read(u64::from(at), &mut b)?;
        if used {
            b[bit / 8] |= 1 << (bit % 8);
        } else {
            b[bit / 8] &= !(1 << (bit % 8));
        }
        Ok(self.disk.write(u64::from(at), &b)?)
    }

    /// Allocate a zeroed data block.
    fn alloc(&mut self) -> Result<u32, FsError> {
        let mut b = [0u8; BLOCK];
        let per = BLOCK as u32 * 8;
        for i in 0..self.total.div_ceil(per) {
            self.disk.read(u64::from(self.bitmap_at + i), &mut b)?;
            for (byte, v) in b.iter().enumerate() {
                if *v == 0xff {
                    continue;
                }
                let n = i * per + byte as u32 * 8 + v.trailing_ones();
                if n >= self.total {
                    return Err(FsError::NoSpace);
                }
                self.mark(n, true)?;
                self.disk.write(u64::from(n), &[0; BLOCK])?;
                return Ok(n);
            }
        }
        Err(FsError::NoSpace)
    }

    fn check(&self, n: u32) -> Result<u32, FsError> {
        if n >= self.data_at && n < self.total {
            Ok(n)
        } else {
            Err(FsError::Corrupt)
        }
    }

    pub fn free_blocks(&mut self) -> Result<u32, FsError> {
        let mut b = [0u8; BLOCK];
        let mut free = 0;
        for n in 0..self.total {
            let bit = n as usize % (BLOCK * 8);
            if bit == 0 {
                self.disk
                    .read(u64::from(self.bitmap_at + n / 4096), &mut b)?;
            }
            free += u32::from(b[bit / 8] >> (bit % 8) & 1 == 0);
        }
        Ok(free)
    }

    fn node(&mut self, i: u32) -> Result<Node, FsError> {
        if i >= self.inodes {
            return Err(FsError::NotFound);
        }
        let mut b = [0u8; BLOCK];
        self.disk
            .read(u64::from(self.table_at + i / PER_BLOCK as u32), &mut b)?;
        Ok(Node::load(&b[i as usize % PER_BLOCK * INODE..]))
    }

    fn set_node(&mut self, i: u32, n: &Node) -> Result<(), FsError> {
        let mut b = [0u8; BLOCK];
        let at = self.table_at + i / PER_BLOCK as u32;
        self.disk.read(u64::from(at), &mut b)?;
        n.store(&mut b[i as usize % PER_BLOCK * INODE..][..INODE]);
        Ok(self.disk.write(u64::from(at), &b)?)
    }

    fn live(&mut self, f: File) -> Result<Node, FsError> {
        let n = self.node(f.inode)?;
        if n.name_len == 0 || n.generation != f.generation {
            return Err(FsError::NotFound);
        }
        Ok(n)
    }

    pub fn lookup(&mut self, name: &[u8]) -> Result<File, FsError> {
        if name.is_empty() || name.len() > NAME_MAX || name.contains(&0) {
            return Err(FsError::BadName);
        }
        for i in 0..self.inodes {
            let n = self.node(i)?;
            if n.name_len != 0 && n.name() == name {
                return Ok(File {
                    inode: i,
                    generation: n.generation,
                });
            }
        }
        Err(FsError::NotFound)
    }

    pub fn create(&mut self, name: &[u8]) -> Result<File, FsError> {
        match self.lookup(name) {
            Err(FsError::NotFound) => {}
            other => return other,
        }
        for i in 0..self.inodes {
            let old = self.node(i)?;
            if old.name_len == 0 {
                let mut n = Node::load(&[0; INODE]);
                n.name[..name.len()].copy_from_slice(name);
                n.name_len = name.len() as u32;
                n.generation = old.generation.wrapping_add(1);
                self.set_node(i, &n)?;
                return Ok(File {
                    inode: i,
                    generation: n.generation,
                });
            }
        }
        Err(FsError::NoSpace)
    }

    /// The `index`th existing file's name, copied into `out`; returns its length.
    pub fn list(&mut self, index: usize, out: &mut [u8; NAME_MAX]) -> Result<usize, FsError> {
        let mut seen = 0;
        for i in 0..self.inodes {
            let n = self.node(i)?;
            if n.name_len != 0 {
                if seen == index {
                    let len = n.name().len();
                    out[..len].copy_from_slice(n.name());
                    return Ok(len);
                }
                seen += 1;
            }
        }
        Err(FsError::NotFound)
    }

    pub fn size(&mut self, f: File) -> Result<u64, FsError> {
        Ok(self.live(f)?.size as u64)
    }

    /// Entry `i` of pointer block `table`, allocating it if asked.
    fn entry(&mut self, table: u32, i: usize, alloc: bool) -> Result<u32, FsError> {
        let mut b = [0u8; BLOCK];
        let table = self.check(table)?;
        self.disk.read(u64::from(table), &mut b)?;
        let mut v = get32(&b, i * 4);
        if v == 0 && alloc {
            v = self.alloc()?;
            put32(&mut b, i * 4, v);
            self.disk.write(u64::from(table), &b)?;
        }
        Ok(v)
    }

    /// Disk block holding file block `idx` (0 = hole).
    fn map(&mut self, n: &mut Node, idx: usize, alloc: bool) -> Result<u32, FsError> {
        let top = |fs: &mut Self, v: &mut u32| -> Result<u32, FsError> {
            if *v == 0 && alloc {
                *v = fs.alloc()?;
            }
            Ok(*v)
        };
        if idx < DIRECT {
            return top(self, &mut n.direct[idx]);
        }
        let idx = idx - DIRECT;
        if idx < PTRS {
            let t = top(self, &mut n.single)?;
            return if t == 0 {
                Ok(0)
            } else {
                self.entry(t, idx, alloc)
            };
        }
        let idx = idx - PTRS;
        if idx >= PTRS * PTRS {
            return Err(FsError::TooBig);
        }
        let t = top(self, &mut n.double)?;
        if t == 0 {
            return Ok(0);
        }
        let mid = self.entry(t, idx / PTRS, alloc)?;
        if mid == 0 {
            return Ok(0);
        }
        self.entry(mid, idx % PTRS, alloc)
    }

    pub fn read(&mut self, f: File, off: u64, out: &mut [u8]) -> Result<usize, FsError> {
        let mut n = self.live(f)?;
        let len = (n.size as u64).saturating_sub(off).min(out.len() as u64) as usize;
        let mut done = 0;
        let mut b = [0u8; BLOCK];
        while done < len {
            let pos = off as usize + done;
            let take = (BLOCK - pos % BLOCK).min(len - done);
            match self.map(&mut n, pos / BLOCK, false)? {
                0 => b.fill(0),
                d => {
                    let d = self.check(d)?;
                    self.disk.read(u64::from(d), &mut b)?;
                }
            }
            out[done..done + take].copy_from_slice(&b[pos % BLOCK..][..take]);
            done += take;
        }
        Ok(len)
    }

    /// Writes all of `data` or returns an error; the size only covers what was written.
    pub fn write(&mut self, f: File, off: u64, data: &[u8]) -> Result<usize, FsError> {
        let mut n = self.live(f)?;
        let end = off.checked_add(data.len() as u64).ok_or(FsError::TooBig)?;
        if end > MAX_FILE {
            return Err(FsError::TooBig);
        }
        let mut done = 0;
        let mut b = [0u8; BLOCK];
        let mut result = Ok(data.len());
        while done < data.len() {
            let pos = off as usize + done;
            let take = (BLOCK - pos % BLOCK).min(data.len() - done);
            let d = match self
                .map(&mut n, pos / BLOCK, true)
                .and_then(|d| self.check(d))
            {
                Ok(d) => d,
                Err(e) => {
                    result = Err(e);
                    break;
                }
            };
            if take != BLOCK {
                self.disk.read(u64::from(d), &mut b)?;
            }
            b[pos % BLOCK..][..take].copy_from_slice(&data[done..done + take]);
            self.disk.write(u64::from(d), &b)?;
            done += take;
        }
        if done > 0 {
            n.size = n.size.max((off + done as u64) as u32);
        }
        // Stored even on failure so that allocated blocks stay reachable.
        self.set_node(f.inode, &n)?;
        result
    }

    fn free_tree(&mut self, block: u32, depth: u32) -> Result<(), FsError> {
        if block == 0 {
            return Ok(());
        }
        let block = self.check(block)?;
        if depth > 0 {
            let mut b = [0u8; BLOCK];
            self.disk.read(u64::from(block), &mut b)?;
            for i in 0..PTRS {
                self.free_tree(get32(&b, i * 4), depth - 1)?;
            }
        }
        self.mark(block, false)
    }

    fn release(&mut self, old: &Node) -> Result<(), FsError> {
        for d in old.direct {
            self.free_tree(d, 0)?;
        }
        self.free_tree(old.single, 1)?;
        self.free_tree(old.double, 2)
    }

    pub fn truncate(&mut self, f: File) -> Result<(), FsError> {
        let old = self.live(f)?;
        let mut n = old;
        (n.size, n.direct, n.single, n.double) = (0, [0; DIRECT], 0, 0);
        self.set_node(f.inode, &n)?;
        self.release(&old)
    }

    /// Renaming rewrites one inode, so a power cut leaves the old name or the new one.
    pub fn rename(&mut self, from: &[u8], to: &[u8]) -> Result<File, FsError> {
        let f = self.lookup(from)?;
        match self.lookup(to) {
            Err(FsError::NotFound) => {}
            Ok(_) => return Err(FsError::Exists),
            Err(e) => return Err(e),
        }
        let mut n = self.live(f)?;
        n.name = [0; NAME_MAX];
        n.name[..to.len()].copy_from_slice(to);
        n.name_len = to.len() as u32;
        self.set_node(f.inode, &n)?;
        Ok(f)
    }

    pub fn remove(&mut self, name: &[u8]) -> Result<(), FsError> {
        let f = self.lookup(name)?;
        let old = self.live(f)?;
        let mut n = Node::load(&[0; INODE]);
        n.generation = old.generation;
        self.set_node(f.inode, &n)?;
        self.release(&old)
    }
}

/// Through the VFS NebFS is one flat directory: a path is simply a name, which may
/// contain '/'. A node holds the inode number and its generation.
impl<D: BlockDevice> Fs<D> {
    fn file(node: u64) -> File {
        File {
            inode: node as u32,
            generation: (node >> 32) as u32,
        }
    }
    fn node_of(f: File) -> u64 {
        u64::from(f.generation) << 32 | u64::from(f.inode)
    }
}

impl<D: BlockDevice> FileSystem for Fs<D> {
    fn lookup(&mut self, path: &[u8]) -> Result<u64, FsError> {
        Fs::lookup(self, path).map(Self::node_of)
    }
    fn create(&mut self, path: &[u8]) -> Result<u64, FsError> {
        Fs::create(self, path).map(Self::node_of)
    }
    fn mkdir(&mut self, _: &[u8]) -> Result<(), FsError> {
        Err(FsError::Unsupported)
    }
    fn remove(&mut self, path: &[u8]) -> Result<(), FsError> {
        Fs::remove(self, path)
    }
    fn rename(&mut self, from: &[u8], to: &[u8]) -> Result<u64, FsError> {
        Fs::rename(self, from, to).map(Self::node_of)
    }
    fn size(&mut self, node: u64) -> Result<u64, FsError> {
        Fs::size(self, Self::file(node))
    }
    fn read(&mut self, node: u64, off: u64, out: &mut [u8]) -> Result<usize, FsError> {
        Fs::read(self, Self::file(node), off, out)
    }
    fn write(&mut self, node: u64, off: u64, data: &[u8]) -> Result<usize, FsError> {
        Fs::write(self, Self::file(node), off, data)
    }
    fn truncate(&mut self, node: u64) -> Result<(), FsError> {
        Fs::truncate(self, Self::file(node))
    }
    fn list(&mut self, index: usize, out: &mut [u8; NAME_MAX]) -> Result<usize, FsError> {
        Fs::list(self, index, out)
    }
    fn free_bytes(&mut self) -> Result<u64, FsError> {
        Ok(u64::from(self.free_blocks()?) * BLOCK as u64)
    }
    fn flush(&mut self) -> Result<(), FsError> {
        Ok(self.disk.flush()?)
    }
}
