//! IEEE 802.11 management frames: asking for networks and reading what answers. Driving a
//! particular Wi-Fi chip (and loading its firmware) is separate work; none is supported
//! yet, and there is no encryption or association.
use super::MacAddress;
use crate::{Error, Result};
use alloc::string::String;
use alloc::vec::Vec;

const BEACON: u8 = 0x80;
const PROBE_REQUEST: u8 = 0x40;
const PROBE_RESPONSE: u8 = 0x50;
const HEADER: usize = 24;
const FIXED: usize = 12;
const ELEMENT_SSID: u8 = 0;
const ELEMENT_RATES: u8 = 1;
const ELEMENT_CHANNEL: u8 = 3;
const ELEMENT_RSN: u8 = 48;
const ELEMENT_VENDOR: u8 = 221;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Security {
    Open,
    Wep,
    Wpa,
    Wpa2,
    Wpa3,
    /// Protected in a way not recognised, such as with an enterprise server.
    Other,
}

#[derive(Debug, PartialEq, Eq, Clone)]
pub struct Network {
    pub bssid: MacAddress,
    /// Empty for a hidden network.
    pub name: String,
    pub channel: u8,
    pub security: Security,
}

/// What a WPA2/WPA3 element's key management list allows.
fn rsn(data: &[u8]) -> Option<Security> {
    let count = |at: usize| -> Option<usize> {
        Some(u16::from_le_bytes([*data.get(at)?, *data.get(at + 1)?]).into())
    };
    // version, group cipher, pairwise count and list, key management count and list
    let pairwise = count(6)?;
    let at = 8 + pairwise.checked_mul(4)?;
    let suites = data.get(at + 2..at + 2 + count(at)?.checked_mul(4)?)?;
    let has = |kind: u8| {
        suites
            .chunks_exact(4)
            .any(|s| s == [0x00, 0x0f, 0xac, kind])
    };
    Some(if has(2) || has(6) {
        Security::Wpa2 // a shared password
    } else if has(8) {
        Security::Wpa3
    } else {
        Security::Other
    })
}

/// Read a beacon or probe response.
pub fn parse(frame: &[u8]) -> Result<Network> {
    if frame.len() < HEADER + FIXED || !matches!(frame[0], BEACON | PROBE_RESPONSE) {
        return Err(Error::Protocol);
    }
    let mut bssid = [0; 6];
    bssid.copy_from_slice(&frame[16..22]);
    let privacy = frame[HEADER + 10] & 0x10 != 0;
    let mut network = Network {
        bssid: MacAddress(bssid),
        name: String::new(),
        channel: 0,
        security: if privacy {
            Security::Wep
        } else {
            Security::Open
        },
    };
    let mut rest = &frame[HEADER + FIXED..];
    let mut has_rsn = false;
    while let [id, length, tail @ ..] = rest {
        let data = tail.get(..usize::from(*length)).ok_or(Error::Protocol)?;
        match *id {
            ELEMENT_SSID if data.len() <= 32 && data.iter().any(|&b| b != 0) => {
                network.name = String::from_utf8_lossy(data).into_owned();
            }
            ELEMENT_CHANNEL => network.channel = data.first().copied().unwrap_or(0),
            ELEMENT_RSN => {
                has_rsn = true;
                network.security = rsn(data).unwrap_or(Security::Other);
            }
            ELEMENT_VENDOR if !has_rsn && data.starts_with(&[0x00, 0x50, 0xf2, 0x01]) => {
                network.security = Security::Wpa;
            }
            _ => {}
        }
        rest = &tail[data.len()..];
    }
    Ok(network)
}

/// A request for every network, or for the one called `name`.
pub fn probe_request(from: MacAddress, name: &str) -> Result<Vec<u8>> {
    if name.len() > 32 {
        return Err(Error::Invalid);
    }
    let mut frame = alloc::vec![PROBE_REQUEST, 0, 0, 0];
    frame.extend_from_slice(&MacAddress::BROADCAST.0);
    frame.extend_from_slice(&from.0);
    frame.extend_from_slice(&MacAddress::BROADCAST.0);
    frame.extend_from_slice(&[0, 0]);
    frame.extend_from_slice(&[ELEMENT_SSID, name.len() as u8]);
    frame.extend_from_slice(name.as_bytes());
    // 1, 2, 5.5 and 11 Mbit/s (basic), then 6, 9, 12, 18.
    frame.extend_from_slice(&[ELEMENT_RATES, 8, 0x82, 0x84, 0x8b, 0x96, 12, 18, 24, 36]);
    Ok(frame)
}

/// Collect one entry per access point, keeping the latest information.
pub fn remember(list: &mut Vec<Network>, found: Network) {
    match list.iter_mut().find(|n| n.bssid == found.bssid) {
        Some(old) => {
            // A hidden network's beacon must not erase a name learnt from a response.
            let name = if found.name.is_empty() {
                core::mem::take(&mut old.name)
            } else {
                found.name.clone()
            };
            *old = Network { name, ..found };
        }
        None => list.push(found),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn beacon(privacy: bool, elements: &[u8]) -> Vec<u8> {
        let mut f = vec![0; HEADER + FIXED];
        f[0] = BEACON;
        f[16..22].copy_from_slice(&[2, 1, 2, 3, 4, 5]);
        f[HEADER + 10] = if privacy { 0x10 } else { 0 };
        f.extend_from_slice(elements);
        f
    }

    #[test]
    fn reads_names_channels_and_security() {
        let mut elements = vec![0, 4];
        elements.extend_from_slice(b"Home");
        elements.extend_from_slice(&[3, 1, 6]);
        let open = parse(&beacon(false, &elements)).unwrap();
        assert_eq!(
            (open.name.as_str(), open.channel, open.security),
            ("Home", 6, Security::Open)
        );
        assert_eq!(parse(&beacon(true, &[])).unwrap().security, Security::Wep);
        let rsn = |akm| {
            vec![
                48, 18, 1, 0, 0, 15, 172, 4, 1, 0, 0, 15, 172, 4, 1, 0, 0, 15, 172, akm,
            ]
        };
        assert_eq!(
            parse(&beacon(true, &rsn(2))).unwrap().security,
            Security::Wpa2
        );
        assert_eq!(
            parse(&beacon(true, &rsn(8))).unwrap().security,
            Security::Wpa3
        );
        assert_eq!(
            parse(&beacon(true, &rsn(1))).unwrap().security,
            Security::Other
        );
        assert_eq!(parse(&beacon(true, &[0, 9, 1])), Err(Error::Protocol));
        assert_eq!(parse(&[BEACON; 10]), Err(Error::Protocol));
        // Damaged frames give errors, never a panic.
        let full = beacon(true, &rsn(2));
        for n in 0..full.len() {
            let _ = parse(&full[..n]);
        }
        for i in HEADER..full.len() {
            let mut bad = full.clone();
            bad[i] = 0xff;
            let _ = parse(&bad);
        }

        let mut list = Vec::new();
        remember(&mut list, open.clone());
        remember(
            &mut list,
            Network {
                name: String::new(),
                channel: 11,
                ..open
            },
        );
        assert_eq!(list.len(), 1);
        assert_eq!((list[0].name.as_str(), list[0].channel), ("Home", 11));
    }

    #[test]
    fn probe_requests_are_broadcast() {
        let f = probe_request(MacAddress([2; 6]), "ab").unwrap();
        assert_eq!(f[..10], [0x40, 0, 0, 0, 255, 255, 255, 255, 255, 255]);
        assert_eq!(f[HEADER..HEADER + 4], [0, 2, b'a', b'b']);
        assert!(probe_request(MacAddress([2; 6]), &"x".repeat(33)).is_err());
    }
}
