//! Networking hardware: the interface network devices implement, Ethernet framing, Wi-Fi
//! management frames and cellular modems.
pub mod modem;
pub mod wifi;

use crate::{Error, Result};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MacAddress(pub [u8; 6]);

impl MacAddress {
    pub const BROADCAST: MacAddress = MacAddress([0xff; 6]);
}

pub trait NetDevice {
    fn mac(&self) -> MacAddress;
    /// Send one Ethernet frame.
    fn transmit(&mut self, frame: &[u8]) -> Result<()>;
    /// Copy a waiting frame into `buffer` and return its length, or `None`.
    fn receive(&mut self, buffer: &mut [u8]) -> Result<Option<usize>>;
}

pub const HEADER: usize = 14;
pub const MTU: usize = 1500;

#[derive(Debug, PartialEq, Eq)]
pub struct Frame<'a> {
    pub to: MacAddress,
    pub from: MacAddress,
    pub ethertype: u16,
    pub payload: &'a [u8],
}

impl<'a> Frame<'a> {
    pub fn parse(bytes: &'a [u8]) -> Result<Frame<'a>> {
        if bytes.len() < HEADER {
            return Err(Error::Protocol);
        }
        let mut to = [0; 6];
        let mut from = [0; 6];
        to.copy_from_slice(&bytes[..6]);
        from.copy_from_slice(&bytes[6..12]);
        Ok(Frame {
            to: MacAddress(to),
            from: MacAddress(from),
            ethertype: u16::from_be_bytes([bytes[12], bytes[13]]),
            payload: &bytes[HEADER..],
        })
    }

    /// Write the frame into `out` and return its length.
    pub fn write(&self, out: &mut [u8]) -> Result<usize> {
        let length = HEADER + self.payload.len();
        if self.payload.len() > MTU || length > out.len() {
            return Err(Error::Invalid);
        }
        out[..6].copy_from_slice(&self.to.0);
        out[6..12].copy_from_slice(&self.from.0);
        out[12..14].copy_from_slice(&self.ethertype.to_be_bytes());
        out[HEADER..length].copy_from_slice(self.payload);
        Ok(length)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_round_trip() {
        let f = Frame {
            to: MacAddress::BROADCAST,
            from: MacAddress([2, 0, 0, 0, 0, 1]),
            ethertype: 0x0800,
            payload: b"hello",
        };
        let mut out = [0; 64];
        let n = f.write(&mut out).unwrap();
        assert_eq!(Frame::parse(&out[..n]), Ok(f));
        assert_eq!(Frame::parse(&out[..13]), Err(Error::Protocol));
    }
}
