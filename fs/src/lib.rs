//! Filesystems. `vfs` joins them into one namespace; `nebfs` is the system's own root
//! filesystem; `fat32` and `ext2` read and write disks made elsewhere.
#![cfg_attr(not(test), no_std)]

extern crate alloc;

pub mod cache;
#[path = "../../kernel/src/calendar.rs"]
pub mod calendar;
pub mod ext2;
pub mod fat32;
pub mod nebfs;
mod tree;
pub mod vfs;

pub use tree::{Directories, Entry};
pub use vfs::{File, FileSystem, NAME_MAX, Vfs};

use core::sync::atomic::{AtomicU32, Ordering::Relaxed};
use nebula_drivers::storage::BlockError;

/// The date given to changed files until the clock is set: 1 January 2026.
const NO_CLOCK: u32 = 1_767_225_600;
static NOW: AtomicU32 = AtomicU32::new(NO_CLOCK);

/// Tell the filesystems the time, in seconds since 1970. 0 means there is no clock.
pub fn set_now(secs: u32) {
    NOW.store(if secs == 0 { NO_CLOCK } else { secs }, Relaxed);
}

pub(crate) fn now() -> u32 {
    NOW.load(Relaxed)
}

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
