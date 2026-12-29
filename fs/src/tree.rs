//! Paths for filesystems with real directories (FAT32, ext2): they implement
//! `Directories`, and this gives them `FileSystem`.
use crate::{FileSystem, FsError, NAME_MAX, Result};
use alloc::vec::Vec;

/// Directories deeper than this are not listed.
const DEPTH: usize = 16;
/// Entries looked at in one listing. A damaged disk whose directories point back at
/// each other must not keep the system busy for ever.
const BUDGET: usize = 100_000;

pub struct Entry {
    pub name: Vec<u8>,
    pub node: u64,
    pub directory: bool,
}

pub trait Directories {
    fn root(&self) -> u64;
    /// The entries of a directory, without "." and "..".
    fn entries(&mut self, dir: u64) -> Result<Vec<Entry>>;
    /// Find `name` in a directory.
    fn child(&mut self, dir: u64, name: &[u8]) -> Result<Entry>;
    /// Add an empty file or directory that does not exist yet.
    fn make(&mut self, dir: u64, name: &[u8], directory: bool) -> Result<u64>;
    /// Remove a file, or an empty directory.
    fn unlink(&mut self, dir: u64, name: &[u8]) -> Result<()>;
    /// Move the file `from` to the free name `to`; returns its node afterwards.
    fn relink(&mut self, from_dir: u64, from: &[u8], to_dir: u64, to: &[u8]) -> Result<u64>;
    fn length(&mut self, node: u64) -> Result<u64>;
    fn read_at(&mut self, node: u64, off: u64, out: &mut [u8]) -> Result<usize>;
    fn write_at(&mut self, node: u64, off: u64, data: &[u8]) -> Result<usize>;
    fn empty(&mut self, node: u64) -> Result<()>;
    fn free(&mut self) -> Result<u64>;
    fn sync(&mut self) -> Result<()>;
}

/// The directory holding the last component of `path`, and that component.
fn parent<'a, T: Directories>(fs: &mut T, path: &'a [u8]) -> Result<(u64, &'a [u8])> {
    let mut parts = path.split(|&b| b == b'/');
    let mut name = parts.next().unwrap_or_default();
    let mut dir = fs.root();
    for next in parts {
        check(name)?;
        let entry = fs.child(dir, name)?;
        if !entry.directory {
            return Err(FsError::NotDirectory);
        }
        dir = entry.node;
        name = next;
    }
    check(name)?;
    Ok((dir, name))
}

fn check(name: &[u8]) -> Result<()> {
    if name.is_empty() || name == b"." || name == b".." {
        return Err(FsError::BadName);
    }
    Ok(())
}

fn file<T: Directories>(fs: &mut T, path: &[u8]) -> Result<u64> {
    let (dir, name) = parent(fs, path)?;
    let entry = fs.child(dir, name)?;
    if entry.directory {
        return Err(FsError::IsDirectory);
    }
    Ok(entry.node)
}

/// Depth-first search for the file number `left` (counting down).
fn walk<T: Directories>(
    fs: &mut T,
    dir: u64,
    path: &mut Vec<u8>,
    depth: usize,
    left: &mut usize,
    budget: &mut usize,
) -> Result<bool> {
    for entry in fs.entries(dir)? {
        *budget = budget.checked_sub(1).ok_or(FsError::Corrupt)?;
        let base = path.len();
        path.extend_from_slice(&entry.name);
        if entry.directory {
            path.push(b'/');
            if depth < DEPTH
                && path.len() < NAME_MAX
                && walk(fs, entry.node, path, depth + 1, left, budget)?
            {
                return Ok(true);
            }
        } else if path.len() <= NAME_MAX {
            if *left == 0 {
                return Ok(true);
            }
            *left -= 1;
        }
        path.truncate(base);
    }
    Ok(false)
}

impl<T: Directories> FileSystem for T {
    fn lookup(&mut self, path: &[u8]) -> Result<u64> {
        file(self, path)
    }
    fn create(&mut self, path: &[u8]) -> Result<u64> {
        let (dir, name) = parent(self, path)?;
        match self.child(dir, name) {
            Ok(e) if e.directory => Err(FsError::IsDirectory),
            Ok(e) => Ok(e.node),
            Err(FsError::NotFound) => self.make(dir, name, false),
            Err(e) => Err(e),
        }
    }
    fn mkdir(&mut self, path: &[u8]) -> Result<()> {
        let (dir, name) = parent(self, path)?;
        match self.child(dir, name) {
            Ok(_) => Err(FsError::Exists),
            Err(FsError::NotFound) => self.make(dir, name, true).map(drop),
            Err(e) => Err(e),
        }
    }
    fn remove(&mut self, path: &[u8]) -> Result<()> {
        let (dir, name) = parent(self, path)?;
        self.unlink(dir, name)
    }
    fn rename(&mut self, from: &[u8], to: &[u8]) -> Result<u64> {
        let (from_dir, from) = parent(self, from)?;
        let (to_dir, to) = parent(self, to)?;
        // Moving a directory would mean rewriting what is inside it; only files move.
        if self.child(from_dir, from)?.directory {
            return Err(FsError::Unsupported);
        }
        match self.child(to_dir, to) {
            Err(FsError::NotFound) => self.relink(from_dir, from, to_dir, to),
            Ok(_) => Err(FsError::Exists),
            Err(e) => Err(e),
        }
    }
    fn size(&mut self, node: u64) -> Result<u64> {
        self.length(node)
    }
    fn read(&mut self, node: u64, off: u64, out: &mut [u8]) -> Result<usize> {
        self.read_at(node, off, out)
    }
    fn write(&mut self, node: u64, off: u64, data: &[u8]) -> Result<usize> {
        self.write_at(node, off, data)
    }
    fn truncate(&mut self, node: u64) -> Result<()> {
        self.empty(node)
    }
    fn list(&mut self, index: usize, out: &mut [u8; NAME_MAX]) -> Result<usize> {
        let mut path = Vec::new();
        let mut left = index;
        let root = self.root();
        let mut budget = BUDGET;
        if !walk(self, root, &mut path, 0, &mut left, &mut budget)? {
            return Err(FsError::NotFound);
        }
        out[..path.len()].copy_from_slice(&path);
        Ok(path.len())
    }
    fn free_bytes(&mut self) -> Result<u64> {
        self.free()
    }
    fn flush(&mut self) -> Result<()> {
        self.sync()
    }
}
