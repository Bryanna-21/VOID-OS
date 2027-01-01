//! The screen lock's PIN: how it is stored, checked and slowed down. No input or output
//! here, so that all of it is tested on the host; `screenlock.rs` keeps the file.
use crate::abi::{PIN_MAX, PIN_MIN};
use crate::sha256;

/// The stored record: `MAGIC`, failures (little-endian `u32`), salt, hash.
pub const RECORD: usize = 4 + 4 + SALT + 32;
pub const SALT: usize = 16;
const MAGIC: [u8; 4] = *b"PIN1";
/// Rounds of SHA-256. It makes each guess cost something; it cannot make a short PIN safe
/// from someone who has copied the disk.
const ROUNDS: u32 = 10_000;

/// Wrong PINs in a row before a wait is forced.
pub const FREE_TRIES: u32 = 5;
const FIRST_WAIT: u64 = 30;
const LONGEST_WAIT: u64 = 15 * 60;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Record {
    /// Wrong PINs since the last right one.
    pub failures: u32,
    salt: [u8; SALT],
    hash: [u8; 32],
}

/// `PIN_MIN` to `PIN_MAX` digits.
pub fn valid(pin: &[u8]) -> bool {
    (PIN_MIN..=PIN_MAX).contains(&pin.len()) && pin.iter().all(u8::is_ascii_digit)
}

fn derive(salt: &[u8; SALT], pin: &[u8]) -> [u8; 32] {
    let mut buf = [0u8; 32 + SALT + PIN_MAX];
    let len = pin.len().min(PIN_MAX);
    buf[32..32 + SALT].copy_from_slice(salt);
    buf[32 + SALT..32 + SALT + len].copy_from_slice(&pin[..len]);
    let end = 32 + SALT + len;
    let mut out = sha256::digest(&buf[32..end]);
    for _ in 1..ROUNDS {
        buf[..32].copy_from_slice(&out);
        out = sha256::digest(&buf[..end]);
    }
    out
}

impl Record {
    pub fn new(pin: &[u8], salt: [u8; SALT]) -> Record {
        Record {
            failures: 0,
            salt,
            hash: derive(&salt, pin),
        }
    }

    /// Whether this is the PIN. Takes the same time however much of the hash agrees.
    pub fn matches(&self, pin: &[u8]) -> bool {
        let seen = derive(&self.salt, pin);
        valid(pin)
            && self
                .hash
                .iter()
                .zip(seen)
                .fold(0, |diff, (a, b)| diff | (a ^ b))
                == 0
    }

    pub fn to_bytes(self) -> [u8; RECORD] {
        let mut out = [0; RECORD];
        out[..4].copy_from_slice(&MAGIC);
        out[4..8].copy_from_slice(&self.failures.to_le_bytes());
        out[8..8 + SALT].copy_from_slice(&self.salt);
        out[8 + SALT..].copy_from_slice(&self.hash);
        out
    }

    /// `None` if it is not a whole, undamaged-looking record.
    pub fn parse(bytes: &[u8]) -> Option<Record> {
        if bytes.len() != RECORD || bytes[..4] != MAGIC {
            return None;
        }
        Some(Record {
            failures: u32::from_le_bytes(bytes[4..8].try_into().ok()?),
            salt: bytes[8..8 + SALT].try_into().ok()?,
            hash: bytes[8 + SALT..].try_into().ok()?,
        })
    }
}

/// Seconds that must pass before the next try after this many wrong ones: none for the
/// first four, then 30, doubling up to fifteen minutes.
pub fn wait_after(failures: u32) -> u64 {
    match failures.checked_sub(FREE_TRIES) {
        None => 0,
        Some(n) => (FIRST_WAIT << n.min(16)).min(LONGEST_WAIT),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_right_pin_matches_and_the_record_survives_storage() {
        let r = Record::new(b"2468", [7; SALT]);
        assert!(r.matches(b"2468"));
        for wrong in [&b"2469"[..], b"246", b"24680", b"", b"abcd", b"2468\0"] {
            assert!(!r.matches(wrong), "{wrong:?}");
        }
        assert_eq!(Record::parse(&r.to_bytes()), Some(r));
        // Another salt gives another hash for the same PIN.
        assert_ne!(Record::new(b"2468", [8; SALT]).hash, r.hash);
    }

    #[test]
    fn damaged_records_are_not_records() {
        let good = Record::new(b"123456", [1; SALT]).to_bytes();
        assert!(Record::parse(&good[..RECORD - 1]).is_none());
        assert!(Record::parse(&[0; RECORD]).is_none());
        assert!(Record::parse(b"").is_none());
    }

    #[test]
    fn pins_are_four_to_eight_digits() {
        assert!(valid(b"0000") && valid(b"12345678"));
        assert!(!valid(b"123") && !valid(b"123456789") && !valid(b"12a4"));
    }

    #[test]
    fn waits_start_after_five_wrong_pins_and_stop_growing() {
        assert_eq!(wait_after(0), 0);
        assert_eq!(wait_after(4), 0);
        assert_eq!(wait_after(5), 30);
        assert_eq!(wait_after(6), 60);
        assert_eq!(wait_after(10), 900);
        assert_eq!(wait_after(u32::MAX), 900);
    }
}
