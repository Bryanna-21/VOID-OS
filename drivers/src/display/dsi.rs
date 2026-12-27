//! MIPI DSI, the serial link to phone panels: building packets and sending the commands
//! that wake a panel. The DSI controller of each chip is a separate driver that
//! implements `DsiHost`; there is none yet.
use crate::{Delay, Error, Result};
use alloc::vec::Vec;

/// Data types (the first header byte).
pub mod data_type {
    pub const DCS_SHORT_WRITE: u8 = 0x05;
    pub const DCS_SHORT_WRITE_PARAM: u8 = 0x15;
    pub const DCS_LONG_WRITE: u8 = 0x39;
}

/// Display Command Set commands every panel understands.
pub mod dcs {
    pub const SOFT_RESET: u8 = 0x01;
    pub const SLEEP_IN: u8 = 0x10;
    pub const SLEEP_OUT: u8 = 0x11;
    pub const DISPLAY_OFF: u8 = 0x28;
    pub const DISPLAY_ON: u8 = 0x29;
    pub const PIXEL_FORMAT: u8 = 0x3a;
}

/// The error-correcting code of a packet header (the three bytes as sent).
pub fn ecc(header: [u8; 3]) -> u8 {
    // The header bits each parity bit covers.
    const MASKS: [u32; 6] = [
        0x00f1_2cb7,
        0x00f2_555b,
        0x0074_9a6d,
        0x00b8_e38e,
        0x00df_03f0,
        0x00ef_fc00,
    ];
    let word = u32::from_le_bytes([header[0], header[1], header[2], 0]);
    MASKS.iter().enumerate().fold(0, |e, (i, m)| {
        e | (((word & m).count_ones() & 1) as u8) << i
    })
}

/// The checksum after a long packet's payload.
pub fn crc(data: &[u8]) -> u16 {
    data.iter().fold(0xffff, |crc, &byte| {
        (0..8).fold(crc ^ u16::from(byte), |c, _| {
            c >> 1 ^ (0x8408 & (c & 1).wrapping_neg())
        })
    })
}

fn header(channel: u8, kind: u8, a: u8, b: u8) -> Result<[u8; 4]> {
    if channel > 3 {
        return Err(Error::Invalid);
    }
    let h = [channel << 6 | kind, a, b];
    Ok([h[0], h[1], h[2], ecc(h)])
}

/// The bytes of a DCS write of `command` and its parameters.
pub fn dcs_packet(channel: u8, command: u8, parameters: &[u8]) -> Result<Vec<u8>> {
    match parameters {
        [] => header(channel, data_type::DCS_SHORT_WRITE, command, 0).map(Vec::from),
        &[p] => header(channel, data_type::DCS_SHORT_WRITE_PARAM, command, p).map(Vec::from),
        _ => {
            let length = u16::try_from(parameters.len() + 1).map_err(|_| Error::Invalid)?;
            let [low, high] = length.to_le_bytes();
            let mut packet = Vec::from(header(channel, data_type::DCS_LONG_WRITE, low, high)?);
            packet.push(command);
            packet.extend_from_slice(parameters);
            let sum = crc(&packet[4..]);
            packet.extend_from_slice(&sum.to_le_bytes());
            Ok(packet)
        }
    }
}

pub trait DsiHost {
    fn send(&mut self, packet: &[u8]) -> Result<()>;
}

/// One step of a panel's start-up sequence, as its maker gives it.
pub struct Step {
    pub command: u8,
    pub parameters: &'static [u8],
    pub wait_ms: u32,
}

/// Leaving sleep and switching on, with the waits the DCS standard requires.
pub const WAKE: [Step; 2] = [
    Step {
        command: dcs::SLEEP_OUT,
        parameters: &[],
        wait_ms: 120,
    },
    Step {
        command: dcs::DISPLAY_ON,
        parameters: &[],
        wait_ms: 20,
    },
];

pub fn run(
    host: &mut impl DsiHost,
    delay: &mut impl Delay,
    channel: u8,
    steps: &[Step],
) -> Result<()> {
    for step in steps {
        host.send(&dcs_packet(channel, step.command, step.parameters)?)?;
        delay.delay_us(step.wait_ms.saturating_mul(1000));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_packets() {
        // Widely published sleep-out and display-on packets.
        assert_eq!(
            dcs_packet(0, dcs::SLEEP_OUT, &[]).unwrap(),
            [5, 0x11, 0, 0x36]
        );
        assert_eq!(
            dcs_packet(0, dcs::DISPLAY_ON, &[]).unwrap(),
            [5, 0x29, 0, 0x1c]
        );
        assert_eq!(crc(b"123456789"), 0x6f91);
        let long = dcs_packet(1, 0x2a, &[0, 0, 4, 0x37]).unwrap();
        assert_eq!(long[..3], [0x79, 5, 0]);
        assert_eq!(long.len(), 4 + 5 + 2);
        assert_eq!(long[9..], crc(&long[4..9]).to_le_bytes());
        assert_eq!(dcs_packet(4, 0, &[]), Err(Error::Invalid));
    }

    /// The code must locate any single wrong bit, so every bit needs its own pattern.
    #[test]
    fn every_single_bit_error_is_distinct() {
        let base = ecc([0x39, 0x12, 0x34]);
        let mut seen = std::collections::BTreeSet::new();
        for bit in 0..24 {
            let mut h = [0x39, 0x12, 0x34];
            h[bit / 8] ^= 1 << (bit % 8);
            let syndrome = ecc(h) ^ base;
            assert!(syndrome.count_ones() >= 2, "bit {bit}");
            assert!(seen.insert(syndrome), "bit {bit}");
        }
    }
}
