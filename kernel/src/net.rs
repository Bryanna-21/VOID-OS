//! The network card joined to the protocol stack. Nothing runs on its own: each network
//! system call moves whatever has arrived and whatever is waiting to go.
use crate::arch;
use crate::drivers::virtio_net::VirtioNet;
use crate::sched;
use nebula_core::error::{KernelError, Result};
use nebula_core::fdt::BootInfo;
use nebula_core::netstack::{Error, Stack};

struct Net {
    card: VirtioNet,
    stack: Stack,
}

static mut NET: Option<Net> = None;

/// Requires the kernel lock (or single-CPU boot).
fn net() -> Option<&'static mut Net> {
    // SAFETY: serialised by the caller as documented.
    unsafe { (*(&raw mut NET)).as_mut() }
}

impl Net {
    fn pump(&mut self) {
        let stack = &mut self.stack;
        stack.poll(sched::scheduler().now);
        // Bounded, so a busy network cannot keep the kernel here for ever.
        for _ in 0..64 {
            if !self.card.receive(|frame| stack.input(frame)) {
                break;
            }
        }
        while let Some(frame) = stack.take_frame() {
            self.card.send(&frame);
        }
    }
}

pub fn init(info: &BootInfo) {
    let Some(card) = VirtioNet::probe(&info.virtio[..info.virtio_count]) else {
        return;
    };
    let m = card.mac;
    kprintln!(
        "network: virtio-net {:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}",
        m[0],
        m[1],
        m[2],
        m[3],
        m[4],
        m[5]
    );
    let seed = arch::counter() as u32 ^ u32::from_le_bytes([m[2], m[3], m[4], m[5]]);
    let mut net = Net {
        stack: Stack::new(m, seed),
        card,
    };
    // Ask for an address now, so that it is likely to be there when first needed.
    net.pump();
    // SAFETY: single-CPU boot.
    unsafe { *(&raw mut NET) = Some(net) };
}

/// Run `f` on the stack, moving frames before and after.
pub fn with<T>(f: impl FnOnce(&mut Stack) -> core::result::Result<T, Error>) -> Result<T> {
    let net = net().ok_or(KernelError::NotFound)?;
    net.pump();
    let result = f(&mut net.stack);
    net.pump();
    result.map_err(|e| match e {
        Error::Again => KernelError::Again,
        Error::Peer => KernelError::Peer,
        Error::Down => KernelError::Io,
        Error::Invalid => KernelError::Invalid,
        Error::Full => KernelError::NoSpace,
        Error::NotFound => KernelError::NotFound,
    })
}

/// A program has ended: close what it left open.
pub fn release(pid: usize) {
    if let Some(net) = net() {
        net.stack.release(pid);
        net.pump();
    }
}
