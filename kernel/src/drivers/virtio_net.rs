//! virtio-net: whole Ethernet frames in and out, polled.
use super::virtio::{self, DEVICE_WRITES, Queue};
use crate::mm;
use nebula_core::frame::PAGE;

const DEVICE: u32 = 1;
const FEATURE_MAC: u32 = 1 << 5;
/// What the device puts before each frame.
const HEADER: usize = 12;
const BUFFER: usize = 2048;
const RECEIVE: u16 = 16;
/// The longest frame carried.
pub const FRAME: usize = 1514;

pub struct VirtioNet {
    rx: Queue,
    tx: Queue,
    buffers: usize,
    send_buffer: usize,
    /// A frame is with the device and its buffer may not be touched.
    sending: bool,
    pub mac: [u8; 6],
}

impl VirtioNet {
    /// The network card in one of these slots, if there is one.
    pub fn probe(slots: &[u64]) -> Option<VirtioNet> {
        let base = slots
            .iter()
            .map(|&a| a as usize)
            .find(|&a| virtio::device_id(a) == Some(DEVICE))?;
        let frames = (RECEIVE as usize * BUFFER) / PAGE as usize;
        // Two rings, the receive buffers and one to send from.
        let memory = mm::frames().alloc_contig(frames + 3)? as usize;
        let page = PAGE as usize;
        let features = virtio::negotiate(base, FEATURE_MAC)?;
        let mut rx = Queue::attach(base, 0, memory)?;
        let tx = Queue::attach(base, 1, memory + page)?;
        let send_buffer = memory + 2 * page;
        let buffers = memory + 3 * page;
        for i in 0..RECEIVE {
            rx.describe(
                i,
                buffers + usize::from(i) * BUFFER,
                BUFFER as u32,
                DEVICE_WRITES,
                0,
            );
            rx.offer(i);
        }
        virtio::ready(base);
        rx.notify();
        let mut mac = [2, 0x56, 0x4f, 0x49, 0x44, 1];
        if features & FEATURE_MAC != 0 {
            for (i, b) in mac.iter_mut().enumerate() {
                *b = virtio::config_byte(base, i);
            }
        }
        Some(VirtioNet {
            rx,
            tx,
            buffers,
            send_buffer,
            sending: false,
            mac,
        })
    }

    /// Hand the next received frame to `f`. False when there is none.
    pub fn receive(&mut self, f: impl FnOnce(&[u8])) -> bool {
        let Some((i, written)) = self.rx.take_length() else {
            return false;
        };
        let i = i % RECEIVE;
        let length = (written as usize).min(BUFFER);
        if length > HEADER {
            // SAFETY: the device has finished with this buffer until it is offered again.
            let frame = unsafe {
                core::slice::from_raw_parts(
                    (self.buffers + usize::from(i) * BUFFER + HEADER) as *const u8,
                    length - HEADER,
                )
            };
            f(frame);
        }
        self.rx.offer(i);
        self.rx.notify();
        true
    }

    /// Send one frame. It is dropped if the device does not take it, as on any network.
    pub fn send(&mut self, frame: &[u8]) {
        if frame.len() > FRAME || !self.wait() {
            return;
        }
        // SAFETY: our own frame, which the device is not using.
        unsafe {
            core::ptr::write_bytes(self.send_buffer as *mut u8, 0, HEADER);
            core::ptr::copy_nonoverlapping(
                frame.as_ptr(),
                (self.send_buffer + HEADER) as *mut u8,
                frame.len(),
            );
        }
        self.tx
            .describe(0, self.send_buffer, (HEADER + frame.len()) as u32, 0, 0);
        self.tx.offer(0);
        self.sending = true;
        self.tx.notify();
    }

    /// Wait, for a bounded time, until the send buffer is free.
    fn wait(&mut self) -> bool {
        for _ in 0..10_000_000u32 {
            if !self.sending || self.tx.take().is_some() {
                self.sending = false;
                return true;
            }
            core::hint::spin_loop();
        }
        false
    }
}
