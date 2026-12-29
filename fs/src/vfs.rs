//! One namespace over several filesystems. The root filesystem holds every path except
//! those under `mnt/NAME/`, which belong to the volume mounted with that name. Open files
//! are numbered, so that a handle stays small and stops working when its file is removed.
//! A call that changes a volume flushes its disk before it returns.
use crate::{FsError, Result};
use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;

/// Longest path, in bytes. The system call interface uses the same limit.
pub const NAME_MAX: usize = 56;
/// Files that may be known at once before the oldest dead entries are reused.
const OPEN_MAX: usize = 4096;
const MOUNT_POINT: &[u8] = b"mnt/";

/// What every filesystem offers. Paths are relative to its own root; a node is a number
/// it gives to an existing file.
pub trait FileSystem {
    fn lookup(&mut self, path: &[u8]) -> Result<u64>;
    /// The file at `path`, made empty if it does not exist. The directory must exist.
    fn create(&mut self, path: &[u8]) -> Result<u64>;
    fn mkdir(&mut self, path: &[u8]) -> Result<()>;
    fn remove(&mut self, path: &[u8]) -> Result<()>;
    /// Give a file a new name, which must not be taken. Returns its node afterwards.
    fn rename(&mut self, from: &[u8], to: &[u8]) -> Result<u64>;
    fn size(&mut self, node: u64) -> Result<u64>;
    fn read(&mut self, node: u64, off: u64, out: &mut [u8]) -> Result<usize>;
    fn write(&mut self, node: u64, off: u64, data: &[u8]) -> Result<usize>;
    /// Make the file empty.
    fn truncate(&mut self, node: u64) -> Result<()>;
    /// The path of the `index`th file, written into `out`; returns its length.
    fn list(&mut self, index: usize, out: &mut [u8; NAME_MAX]) -> Result<usize>;
    fn free_bytes(&mut self) -> Result<u64>;
    fn flush(&mut self) -> Result<()>;
}

/// An open file.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct File {
    pub index: u32,
    pub generation: u32,
}

struct Known {
    volume: usize,
    node: u64,
    generation: u32,
    live: bool,
}

struct Volume {
    /// Empty for the root.
    name: String,
    fs: Box<dyn FileSystem>,
}

pub struct Vfs {
    volumes: Vec<Volume>,
    known: Vec<Known>,
}

impl Vfs {
    pub fn new(root: Box<dyn FileSystem>) -> Self {
        Vfs {
            volumes: alloc::vec![Volume {
                name: String::new(),
                fs: root
            }],
            known: Vec::new(),
        }
    }

    /// Make `fs` visible under `mnt/name/`.
    pub fn mount(&mut self, name: &str, fs: Box<dyn FileSystem>) -> Result<()> {
        if name.is_empty() || name.contains('/') {
            return Err(FsError::BadName);
        }
        if self.volumes.iter().any(|v| v.name == name) {
            return Err(FsError::Exists);
        }
        self.volumes.push(Volume {
            name: name.into(),
            fs,
        });
        Ok(())
    }

    /// Which volume a path is on, and the path within it.
    fn route<'a>(&self, path: &'a [u8]) -> Result<(usize, &'a [u8])> {
        if path.is_empty() || path.len() > NAME_MAX || path.contains(&0) {
            return Err(FsError::BadName);
        }
        let Some(rest) = path.strip_prefix(MOUNT_POINT) else {
            return Ok((0, path));
        };
        let end = rest.iter().position(|&b| b == b'/').unwrap_or(rest.len());
        let volume = self
            .volumes
            .iter()
            .skip(1)
            .position(|v| v.name.as_bytes() == &rest[..end])
            .ok_or(FsError::NotFound)?
            + 1;
        match rest.get(end + 1..) {
            Some(inner) if !inner.is_empty() => Ok((volume, inner)),
            _ => Err(FsError::IsDirectory),
        }
    }

    /// The handle for a node, the same one each time while the file exists.
    fn handle(&mut self, volume: usize, node: u64) -> Result<File> {
        let found = self
            .known
            .iter()
            .position(|k| k.live && k.volume == volume && k.node == node);
        let index = match found {
            Some(i) => i,
            None => {
                let new = Known {
                    volume,
                    node,
                    generation: 0,
                    live: true,
                };
                if self.known.len() < OPEN_MAX {
                    self.known.push(new);
                    self.known.len() - 1
                } else {
                    let i = self
                        .known
                        .iter()
                        .position(|k| !k.live)
                        .ok_or(FsError::NoSpace)?;
                    let generation = self.known[i].generation.wrapping_add(1);
                    self.known[i] = Known { generation, ..new };
                    i
                }
            }
        };
        Ok(File {
            index: index as u32,
            generation: self.known[index].generation,
        })
    }

    fn node(&mut self, f: File) -> Result<(&mut dyn FileSystem, u64)> {
        let k = self
            .known
            .get(f.index as usize)
            .filter(|k| k.live && k.generation == f.generation)
            .ok_or(FsError::NotFound)?;
        Ok((self.volumes[k.volume].fs.as_mut(), k.node))
    }

    pub fn lookup(&mut self, path: &[u8]) -> Result<File> {
        let (v, inner) = self.route(path)?;
        let node = self.volumes[v].fs.lookup(inner)?;
        self.handle(v, node)
    }

    pub fn create(&mut self, path: &[u8]) -> Result<File> {
        let (v, inner) = self.route(path)?;
        let node = self.volumes[v].fs.create(inner)?;
        self.volumes[v].fs.flush()?;
        self.handle(v, node)
    }

    pub fn mkdir(&mut self, path: &[u8]) -> Result<()> {
        let (v, inner) = self.route(path)?;
        self.volumes[v].fs.mkdir(inner)?;
        self.volumes[v].fs.flush()
    }

    pub fn remove(&mut self, path: &[u8]) -> Result<()> {
        let (v, inner) = self.route(path)?;
        let node = self.volumes[v].fs.lookup(inner);
        self.volumes[v].fs.remove(inner)?;
        // A removed directory has no handles; a removed file's handles stop working.
        if let Ok(node) = node {
            for k in &mut self.known {
                if k.volume == v && k.node == node {
                    k.live = false;
                }
            }
        }
        self.volumes[v].fs.flush()
    }

    /// Rename or move a file within one volume. Open handles follow it.
    pub fn rename(&mut self, from: &[u8], to: &[u8]) -> Result<()> {
        let (v, from) = self.route(from)?;
        let (other, to) = self.route(to)?;
        if v != other {
            return Err(FsError::Unsupported);
        }
        let old = self.volumes[v].fs.lookup(from)?;
        let new = self.volumes[v].fs.rename(from, to)?;
        for k in &mut self.known {
            if k.volume == v && k.node == old {
                k.node = new;
            }
        }
        self.volumes[v].fs.flush()
    }

    pub fn size(&mut self, f: File) -> Result<u64> {
        let (fs, node) = self.node(f)?;
        fs.size(node)
    }

    pub fn read(&mut self, f: File, off: u64, out: &mut [u8]) -> Result<usize> {
        let (fs, node) = self.node(f)?;
        fs.read(node, off, out)
    }

    pub fn write(&mut self, f: File, off: u64, data: &[u8]) -> Result<usize> {
        let (fs, node) = self.node(f)?;
        let done = fs.write(node, off, data)?;
        fs.flush()?;
        Ok(done)
    }

    pub fn truncate(&mut self, f: File) -> Result<()> {
        let (fs, node) = self.node(f)?;
        fs.truncate(node)?;
        fs.flush()
    }

    /// Every file of every volume in turn, as full paths. Paths longer than `NAME_MAX`
    /// cannot be named and are skipped.
    pub fn list(&mut self, index: usize, out: &mut [u8; NAME_MAX]) -> Result<usize> {
        let mut index = index;
        for v in 0..self.volumes.len() {
            let mut prefix = Vec::new();
            if v > 0 {
                prefix.extend_from_slice(MOUNT_POINT);
                prefix.extend_from_slice(self.volumes[v].name.as_bytes());
                prefix.push(b'/');
            }
            let mut inner = [0u8; NAME_MAX];
            let mut at = 0;
            loop {
                let len = match self.volumes[v].fs.list(at, &mut inner) {
                    Ok(len) => len,
                    Err(FsError::NotFound) => break,
                    // A damaged mounted volume must not hide the others.
                    Err(e) if v == 0 => return Err(e),
                    Err(_) => break,
                };
                at += 1;
                if prefix.len() + len > NAME_MAX {
                    continue;
                }
                if index == 0 {
                    out[..prefix.len()].copy_from_slice(&prefix);
                    out[prefix.len()..][..len].copy_from_slice(&inner[..len]);
                    return Ok(prefix.len() + len);
                }
                index -= 1;
            }
        }
        Err(FsError::NotFound)
    }

    /// Free space on the root filesystem.
    pub fn free_bytes(&mut self) -> Result<u64> {
        self.volumes[0].fs.free_bytes()
    }

    pub fn flush(&mut self) -> Result<()> {
        for v in &mut self.volumes {
            v.fs.flush()?;
        }
        Ok(())
    }
}
