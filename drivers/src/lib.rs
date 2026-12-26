//! The hardware abstraction layer: the traits the rest of the system uses to reach
//! devices. So far only block storage; the other buses and devices follow.
#![cfg_attr(not(test), no_std)]

extern crate alloc;

pub mod storage;
