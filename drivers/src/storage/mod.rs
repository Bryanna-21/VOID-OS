//! Storage devices.
pub mod block;
pub mod sdhci;
pub mod ufs;

pub use block::{BlockDevice, BlockError, MemDisk, Partition, SECTOR, Shared, partitions};
