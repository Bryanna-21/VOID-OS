//! virtio-console, port 0: a plain stream of bytes in and out, polled. In the emulator it
//! stands where a phone's modem would be.
use super::virtio::{self, DEVICE_WRITES, Queue};
use crate::mm;
use nebula_core::frame::PAGE;

const DEVICE: u32 = 3;
const RECEIVE: u16 = 16;
const BUFFER: usize = 128;
/// Most bytes taken from one write.
pub const SEND: usize = 512;

pub struct VirtioSerial {
    rx: Queue,
    tx: Queue,
    buffers: usize,
    send_buffer: usize,
    sending: bool,
    /// The buffer being read out: which, how long and how far.
    held: Option<(u16, usize, usize)>,
}

impl VirtioSerial {
    pub fn probe(slots: &[u64]) -> Option<VirtioSerial> {
        let base = slots
            .iter()
            .map(|&a| a as usize)
            .find(|&a| virtio::device_id(a) == Some(DEVICE))?;
        // Two rings, then one frame for receiving and one for sending.
        let page = PAGE as usize;
        let memory = mm::frames().alloc_contig(4)? as usize;
        virtio::negotiate(base, 0)?;
        let mut rx = Queue::attach(base, 0, memory)?;
        let tx = Queue::attach(base, 1, memory + page)?;
        let buffers = memory + 2 * page;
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
        Some(VirtioSerial {
            rx,
            tx,
            buffers,
            send_buffer: memory + 3 * page,
            sending: false,
            held: None,
        })
    }

    /// Fill `out` with what has arrived; returns how much that was.
    pub fn read(&mut self, out: &mut [u8]) -> usize {
        let mut done = 0;
        while done < out.len() {
            let (i, len, at) = match self.held {
                Some(h) => h,
                None => {
                    let Some((i, written)) = self.rx.take_length() else {
                        break;
                    };
                    (i % RECEIVE, (written as usize).min(BUFFER), 0)
                }
            };
            let n = (len - at).min(out.len() - done);
            // SAFETY: the device has finished with this buffer until it is offered again,
            // and `at + n` is within it.
            unsafe {
                core::ptr::copy_nonoverlapping(
                    (self.buffers + usize::from(i) * BUFFER + at) as *const u8,
                    out[done..].as_mut_ptr(),
                    n,
                )
            };
            done += n;
            if at + n == len {
                self.held = None;
                self.rx.offer(i);
                self.rx.notify();
            } else {
                self.held = Some((i, len, at + n));
            }
        }
        done
    }

    /// Send all of `data` (at most `SEND` bytes). False if the device is not taking any.
    pub fn write(&mut self, data: &[u8]) -> bool {
        if data.is_empty() || data.len() > SEND || !self.free() {
            return false;
        }
        // SAFETY: our own frame, which the device is not using.
        unsafe {
            core::ptr::copy_nonoverlapping(data.as_ptr(), self.send_buffer as *mut u8, data.len())
        };
        self.tx
            .describe(0, self.send_buffer, data.len() as u32, 0, 0);
        self.tx.offer(0);
        self.sending = true;
        self.tx.notify();
        true
    }

    /// Wait, for a bounded time, until the send buffer is free.
    fn free(&mut self) -> bool {
        for _ in 0..1_000_000u32 {
            if !self.sending || self.tx.take().is_some() {
                self.sending = false;
                return true;
            }
            core::hint::spin_loop();
        }
        false
    }
}
