//! The network for programs. Every call needs a handle that carries `RIGHT_NET`; the
//! waiting ones give up after a time.
use crate::abi::*;
use crate::syscall::{call, sleep, ticks};
use crate::ui::Text;

/// How long one step may take, in ticks.
pub const PATIENCE: usize = 1500;

#[derive(Clone, Copy, Debug, Default)]
pub struct Status {
    pub ip: u32,
    pub mask: u32,
    pub gateway: u32,
    pub dns: u32,
    pub mac: [u8; 6],
}

pub fn status(handle: usize) -> Result<Status, isize> {
    let mut b = [0u8; NET_BYTES];
    let r = call(SYS_NET_STATUS, [handle, b.as_mut_ptr() as usize, 0, 0, 0]);
    if r < 0 {
        return Err(r);
    }
    let word = |i: usize| u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
    let mut mac = [0; 6];
    mac.copy_from_slice(&b[16..22]);
    Ok(Status {
        ip: word(0),
        mask: word(4),
        gateway: word(8),
        dns: word(12),
        mac,
    })
}

/// Ask again until the answer is not "not yet".
fn wait(mut f: impl FnMut() -> isize) -> isize {
    let start = ticks();
    loop {
        let r = f();
        if r != E_AGAIN || ticks().wrapping_sub(start) >= PATIENCE {
            return r;
        }
        sleep(1);
    }
}

/// Wait until the machine has an address.
pub fn up(handle: usize) -> Result<Status, isize> {
    let mut found = Status::default();
    let r = wait(|| match status(handle) {
        Ok(s) if s.ip != 0 => {
            found = s;
            0
        }
        Ok(_) => E_AGAIN,
        Err(e) => e,
    });
    match r {
        0 => Ok(found),
        E_AGAIN => Err(E_IO),
        e => Err(e),
    }
}

pub fn ip_text(ip: u32) -> Text {
    let [a, b, c, d] = ip.to_be_bytes();
    Text::of(format_args!("{a}.{b}.{c}.{d}"))
}

pub fn resolve(handle: usize, host: &str) -> Result<u32, isize> {
    up(handle)?;
    let mut ip = 0u32;
    let r = wait(|| {
        call(
            SYS_RESOLVE,
            [
                handle,
                host.as_ptr() as usize,
                host.len(),
                core::ptr::addr_of_mut!(ip) as usize,
                0,
            ],
        )
    });
    if r < 0 { Err(r) } else { Ok(ip) }
}

/// The round trip to `ip` in ticks.
pub fn ping(handle: usize, ip: u32) -> Result<usize, isize> {
    up(handle)?;
    let r = wait(|| call(SYS_PING, [handle, ip as usize, 0, 0, 0]));
    if r < 0 { Err(r) } else { Ok(r as usize) }
}

/// A TCP connection, closed when dropped.
pub struct Tcp {
    handle: usize,
    socket: usize,
}

impl Tcp {
    pub fn connect(handle: usize, ip: u32, port: u16) -> Result<Tcp, isize> {
        let socket = call(SYS_SOCKET, [handle, SOCKET_TCP, 0, 0, 0]);
        if socket < 0 {
            return Err(socket);
        }
        let tcp = Tcp {
            handle,
            socket: socket as usize,
        };
        let r = wait(|| {
            call(
                SYS_CONNECT,
                [handle, tcp.socket, ip as usize, port.into(), 0],
            )
        });
        if r < 0 { Err(r) } else { Ok(tcp) }
    }

    pub fn send_all(&self, mut data: &[u8]) -> Result<(), isize> {
        while !data.is_empty() {
            let n = wait(|| {
                call(
                    SYS_SEND_NET,
                    [
                        self.handle,
                        self.socket,
                        data.as_ptr() as usize,
                        data.len(),
                        0,
                    ],
                )
            });
            if n <= 0 {
                return Err(if n == 0 { E_IO } else { n });
            }
            data = &data[n as usize..];
        }
        Ok(())
    }

    /// Wait for some data; 0 when the other end has finished.
    pub fn receive(&self, out: &mut [u8]) -> Result<usize, isize> {
        let n = wait(|| {
            call(
                SYS_RECV_NET,
                [
                    self.handle,
                    self.socket,
                    out.as_mut_ptr() as usize,
                    out.len(),
                    0,
                ],
            )
        });
        if n < 0 { Err(n) } else { Ok(n as usize) }
    }
}

impl Drop for Tcp {
    fn drop(&mut self) {
        call(SYS_SOCKET_CLOSE, [self.handle, self.socket, 0, 0, 0]);
    }
}

pub fn describe(error: isize) -> &'static str {
    match error {
        E_IO => "no network",
        E_PEER => "the other end does not answer",
        E_NOENT => "not found",
        E_PERM => "the network is not allowed",
        E_AGAIN => "it took too long",
        E_NOSPC => "too many connections",
        e => crate::io::describe(e),
    }
}
