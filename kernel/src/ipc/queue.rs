//! Message endpoints: bounded queues of fixed-size messages, each optionally carrying one
//! capability. An endpoint lives while any handle or queued message refers to it.
use crate::abi::*;
use crate::cap::{Cap, Object};
use crate::error::{KernelError, Result};

pub const MAX_ENDPOINTS: usize = 32;
pub const DEPTH: usize = 4;

#[derive(Clone, Copy)]
pub struct Message {
    pub data: [u8; MSG_BYTES],
    pub cap: Option<Cap>,
}

#[derive(Clone, Copy)]
struct Endpoint {
    /// Handles and queued capabilities that refer here.
    refs: u32,
    queue: [Option<Message>; DEPTH],
    head: usize,
    len: usize,
}

const FREE: Endpoint = Endpoint {
    refs: 0,
    queue: [None; DEPTH],
    head: 0,
    len: 0,
};

pub struct Endpoints {
    e: [Endpoint; MAX_ENDPOINTS],
}

impl Default for Endpoints {
    fn default() -> Self {
        Self::new()
    }
}

impl Endpoints {
    pub const fn new() -> Self {
        Endpoints {
            e: [FREE; MAX_ENDPOINTS],
        }
    }
    pub fn create(&mut self) -> Result<u16> {
        let i = self
            .e
            .iter()
            .position(|e| e.refs == 0)
            .ok_or(KernelError::NoSpace)?;
        self.e[i] = FREE;
        self.e[i].refs = 1;
        Ok(i as u16)
    }
    pub fn refs(&self, id: u16) -> u32 {
        self.e[id as usize].refs
    }
    pub fn retain(&mut self, cap: &Cap) {
        if let Object::Endpoint(id) = cap.object {
            self.e[id as usize].refs += 1;
        }
    }
    /// Drop one reference. Destroying an endpoint releases capabilities queued in it.
    /// (Two endpoints queued inside each other stay allocated: a bounded, known leak.)
    pub fn release(&mut self, cap: &Cap) {
        let Object::Endpoint(id) = cap.object else {
            return;
        };
        let e = &mut self.e[id as usize];
        e.refs = e.refs.saturating_sub(1);
        if e.refs == 0 {
            let queued = e.queue;
            *e = FREE;
            for c in queued.iter().flatten().filter_map(|m| m.cap) {
                self.release(&c);
            }
        }
    }
    /// The message's capability must already have been retained by the caller.
    pub fn send(&mut self, id: u16, m: Message) -> Result<()> {
        let e = &mut self.e[id as usize];
        if e.len == DEPTH {
            return Err(KernelError::Again);
        }
        e.queue[(e.head + e.len) % DEPTH] = Some(m);
        e.len += 1;
        Ok(())
    }
    pub fn peek(&self, id: u16) -> Option<Message> {
        let e = &self.e[id as usize];
        e.queue[e.head]
    }
    /// The returned capability's reference passes to the caller.
    pub fn recv(&mut self, id: u16) -> Result<Message> {
        let e = &mut self.e[id as usize];
        let m = e.queue[e.head].take().ok_or(KernelError::Again)?;
        e.head = (e.head + 1) % DEPTH;
        e.len -= 1;
        Ok(m)
    }
}
