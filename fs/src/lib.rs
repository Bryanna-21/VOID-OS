//! Filesystems. `vfs` joins them into one namespace; `nebfs` is the system's own root
//! filesystem; `fat32` and `ext2` read and write disks made elsewhere.
#![cfg_attr(not(test), no_std)]

extern crate alloc;

pub mod cache;
pub mod ext2;
pub mod fat32;
pub mod nebfs;
mod tree;
pub mod vfs;

pub use tree::{Directories, Entry};
pub use vfs::{File, FileSystem, NAME_MAX, Vfs};

use nebula_drivers::storage::BlockError;

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum FsError {
    Io,
    /// Not a filesystem of this kind.
    NotFormatted,
    Corrupt,
    NoSpace,
    NotFound,
    BadName,
    TooBig,
    NotDirectory,
    IsDirectory,
    NotEmpty,
    Exists,
    /// A valid filesystem using a feature that is not implemented.
    Unsupported,
    ReadOnly,
}

pub type Result<T> = core::result::Result<T, FsError>;

impl From<BlockError> for FsError {
    fn from(_: BlockError) -> Self {
        FsError::Io
    }
}

pub(crate) fn get16(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([b[o], b[o + 1]])
}
pub(crate) fn get32(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}
pub(crate) fn put16(b: &mut [u8], o: usize, v: u16) {
    b[o..o + 2].copy_from_slice(&v.to_le_bytes());
}
pub(crate) fn put32(b: &mut [u8], o: usize, v: u32) {
    b[o..o + 4].copy_from_slice(&v.to_le_bytes());
}
