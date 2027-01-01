//! The network system calls. Each needs a capability that carries `RIGHT_NET`.
use super::Out;
use crate::mm::vmm;
use crate::net;
use crate::sched;
use nebula_core::abi::*;
use nebula_core::error::{KernelError, Result};
use nebula_core::netstack::Kind;

type Args = [usize; 5];

fn caller(handle: usize, rights: u32) -> Result<usize> {
    let p = sched::current().ok_or(KernelError::Invalid)?;
    p.caps.get(handle, rights)?;
    Ok(p.pid)
}

fn value(v: usize) -> Result<Out> {
    Ok(Out::Value(v))
}

pub fn sys_net_status(a: Args) -> Result<Out> {
    caller(a[0], RIGHT_NET).or_else(|_| caller(a[0], RIGHT_SYSTEM))?;
    let mut bytes = [0u8; NET_BYTES];
    net::with(|s| {
        let c = s.config().unwrap_or_default();
        for (i, w) in [c.ip, c.mask, c.gateway, c.dns].iter().enumerate() {
            bytes[i * 4..i * 4 + 4].copy_from_slice(&w.to_le_bytes());
        }
        bytes[16..22].copy_from_slice(&s.mac());
        Ok(())
    })?;
    vmm::copy_out(a[1] as u64, &bytes)?;
    value(0)
}

pub fn sys_socket(a: Args) -> Result<Out> {
    let pid = caller(a[0], RIGHT_NET)?;
    let kind = match a[1] {
        SOCKET_TCP => Kind::Tcp,
        SOCKET_UDP => Kind::Udp,
        _ => return Err(KernelError::Invalid),
    };
    value(net::with(|s| s.open(kind, pid))?)
}

pub fn sys_connect(a: Args) -> Result<Out> {
    let pid = caller(a[0], RIGHT_NET)?;
    let port = u16::try_from(a[3]).map_err(|_| KernelError::Invalid)?;
    net::with(|s| s.connect(a[1], pid, a[2] as u32, port))?;
    value(0)
}

pub fn sys_send_net(a: Args) -> Result<Out> {
    let pid = caller(a[0], RIGHT_NET)?;
    let mut buf = [0u8; 1460];
    let len = a[3].min(buf.len());
    vmm::copy_in(a[2] as u64, &mut buf[..len])?;
    value(net::with(|s| s.send(a[1], pid, &buf[..len]))?)
}

pub fn sys_recv_net(a: Args) -> Result<Out> {
    let pid = caller(a[0], RIGHT_NET)?;
    let mut buf = [0u8; 1460];
    let len = a[3].min(buf.len());
    // Checked before anything is taken off the connection.
    vmm::check_writable(a[2] as u64, len)?;
    let got = net::with(|s| s.receive(a[1], pid, &mut buf[..len]))?;
    vmm::copy_out(a[2] as u64, &buf[..got])?;
    value(got)
}

pub fn sys_socket_close(a: Args) -> Result<Out> {
    let pid = caller(a[0], RIGHT_NET)?;
    net::with(|s| s.close(a[1], pid))?;
    value(0)
}

pub fn sys_resolve(a: Args) -> Result<Out> {
    caller(a[0], RIGHT_NET)?;
    let mut name = [0u8; 253];
    if a[2] == 0 || a[2] > name.len() {
        return Err(KernelError::Invalid);
    }
    vmm::copy_in(a[1] as u64, &mut name[..a[2]])?;
    let ip = net::with(|s| s.resolve(&name[..a[2]]))?;
    vmm::copy_out(a[3] as u64, &ip.to_le_bytes())?;
    value(0)
}

pub fn sys_ping(a: Args) -> Result<Out> {
    let pid = caller(a[0], RIGHT_NET)?;
    let time = net::with(|s| s.ping(pid, a[1] as u32))?;
    value(time as usize)
}
