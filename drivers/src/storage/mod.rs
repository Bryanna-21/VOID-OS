//! Storage devices.
pub mod block;

pub use block::{BlockDevice, BlockError, MemDisk, Partition, SECTOR, Shared, partitions};
