//! Capabilities: a process can only name kernel objects through its own handle table, and
//! every handle carries the rights it was given. Rights can be reduced, never added.
use crate::abi::*;
use crate::error::{KernelError, Result};

pub const MAX_HANDLES: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Object {
    Endpoint(u16),
    Fs,
    Display,
    File { inode: u32, generation: u32 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cap {
    pub object: Object,
    pub rights: u32,
    pub offset: u64,
}

#[derive(Clone, Copy)]
pub struct Table {
    slots: [Option<Cap>; MAX_HANDLES],
}

impl Default for Table {
    fn default() -> Self {
        Self::new()
    }
}

impl Table {
    pub const fn new() -> Self {
        Table {
            slots: [None; MAX_HANDLES],
        }
    }
    pub fn insert(&mut self, cap: Cap) -> Result<usize> {
        let i = self
            .slots
            .iter()
            .position(Option::is_none)
            .ok_or(KernelError::NoSpace)?;
        self.slots[i] = Some(cap);
        Ok(i)
    }
    pub fn get(&self, h: usize, need: u32) -> Result<Cap> {
        let c = self
            .slots
            .get(h)
            .copied()
            .flatten()
            .ok_or(KernelError::BadHandle)?;
        if c.rights & need == need {
            Ok(c)
        } else {
            Err(KernelError::Permission)
        }
    }
    pub fn get_mut(&mut self, h: usize) -> Option<&mut Cap> {
        self.slots.get_mut(h)?.as_mut()
    }
    pub fn remove(&mut self, h: usize) -> Result<Cap> {
        self.slots
            .get_mut(h)
            .and_then(Option::take)
            .ok_or(KernelError::BadHandle)
    }
    /// A copy of `h` for another process, with rights reduced to `mask`.
    pub fn delegate(&self, h: usize, mask: u32) -> Result<Cap> {
        let mut c = self.get(h, RIGHT_GRANT)?;
        c.rights &= mask;
        c.offset = 0;
        Ok(c)
    }
    pub fn iter(&self) -> impl Iterator<Item = &Cap> {
        self.slots.iter().flatten()
    }
}
