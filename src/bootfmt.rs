//! On-disk format of the boot disk and the A/B slot policy, shared by the bootloader and
//! the kernel. `tools/mkboot.py` writes the same format.
//!
//! sector 0: superblock | sectors 1 and 2: two copies of the boot control block
//! slot A from sector 2048, slot B from sector 18432; each 8 MiB: one header sector, then
//! the image.
//!
//! The header holds an Ed25519 signature (all zero if unsigned) over
//! `"NEBULA-IMAGE-V1" || arch || size || sha256(image)`, integers little-endian.
use crate::{ed25519, sha256};

pub const SECTOR: usize = 512;
pub const SLOTS: usize = 2;
pub const SLOT_SECTORS: u64 = 16384;
pub const MAX_IMAGE: usize = (SLOT_SECTORS as usize - 1) * SECTOR;
pub const ARCH_AARCH64: u32 = 1;
pub const ARCH_ARMV7: u32 = 2;

const SUPER: &[u8; 4] = b"NBBD";
const CONTROL: &[u8; 4] = b"NBCT";
const IMAGE: &[u8; 4] = b"NBIM";
const VERSION: u32 = 1;

pub fn slot_start(slot: usize) -> u64 {
    2048 + slot as u64 * SLOT_SECTORS
}
pub fn slot_name(slot: usize) -> char {
    if slot == 0 { 'A' } else { 'B' }
}

pub trait Sectors {
    fn read(&mut self, n: u64, buf: &mut [u8; SECTOR]) -> bool;
    fn write(&mut self, n: u64, buf: &[u8; SECTOR]) -> bool;
}

fn get32(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}
fn put32(b: &mut [u8], at: usize, v: u32) {
    b[at..at + 4].copy_from_slice(&v.to_le_bytes());
}

pub fn is_boot_disk(sector0: &[u8; SECTOR]) -> bool {
    sector0.starts_with(SUPER) && get32(sector0, 4) == VERSION
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Slot {
    /// 0 = never boot. Higher wins.
    pub priority: u8,
    /// Attempts left for a slot that has not yet proved itself.
    pub tries: u8,
    pub successful: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Control {
    pub sequence: u32,
    pub slots: [Slot; SLOTS],
    /// Slot the bootloader tried most recently.
    pub last: u8,
}

impl Control {
    pub fn encode(&self) -> [u8; SECTOR] {
        let mut b = [0u8; SECTOR];
        b[..4].copy_from_slice(CONTROL);
        put32(&mut b, 4, self.sequence);
        for (i, s) in self.slots.iter().enumerate() {
            b[8 + i * 4..][..3].copy_from_slice(&[s.priority, s.tries, s.successful as u8]);
        }
        b[16] = self.last;
        let sum = sha256::digest(&b[..SECTOR - 32]);
        b[SECTOR - 32..].copy_from_slice(&sum);
        b
    }

    pub fn decode(b: &[u8; SECTOR]) -> Option<Control> {
        if !b.starts_with(CONTROL) || b[SECTOR - 32..] != sha256::digest(&b[..SECTOR - 32]) {
            return None;
        }
        let slot = |i: usize| Slot {
            priority: b[8 + i * 4],
            tries: b[9 + i * 4],
            successful: b[10 + i * 4] != 0,
        };
        (b[16] < SLOTS as u8).then(|| Control {
            sequence: get32(b, 4),
            slots: [slot(0), slot(1)],
            last: b[16],
        })
    }

    /// The newer of the two copies that is intact.
    pub fn load(d: &mut impl Sectors) -> Option<Control> {
        let mut best: Option<Control> = None;
        for n in [1, 2] {
            let mut b = [0u8; SECTOR];
            if d.read(n, &mut b)
                && let Some(c) = Control::decode(&b)
                && best.is_none_or(|o| c.sequence > o.sequence)
            {
                best = Some(c);
            }
        }
        best
    }

    /// Writes over the older copy, so a power cut leaves the previous one intact.
    pub fn store(&mut self, d: &mut impl Sectors) -> bool {
        self.sequence = self.sequence.wrapping_add(1);
        d.write(1 + (self.sequence % 2) as u64, &self.encode())
    }

    /// The slot to try now, charging an attempt if it is unproven.
    pub fn choose(&mut self) -> Option<usize> {
        let mut best: Option<usize> = None;
        for (i, s) in self.slots.iter().enumerate() {
            if s.priority > 0
                && (s.successful || s.tries > 0)
                && best.is_none_or(|b| s.priority > self.slots[b].priority)
            {
                best = Some(i);
            }
        }
        let i = best?;
        if !self.slots[i].successful {
            self.slots[i].tries -= 1;
        }
        self.last = i as u8;
        Some(i)
    }

    /// The image in `slot` is damaged: never choose it again.
    pub fn disable(&mut self, slot: usize) {
        self.slots[slot] = Slot::default();
    }

    /// Returns whether anything changed.
    pub fn mark_successful(&mut self) -> bool {
        let s = &mut self.slots[self.last as usize];
        if s.successful || s.priority == 0 {
            return false;
        }
        s.successful = true;
        s.tries = 0;
        true
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImageHeader {
    pub arch: u32,
    pub size: u32,
    pub sha256: [u8; 32],
    pub signature: [u8; 64],
}

impl ImageHeader {
    pub fn encode(&self) -> [u8; SECTOR] {
        let mut b = [0u8; SECTOR];
        b[..4].copy_from_slice(IMAGE);
        put32(&mut b, 4, VERSION);
        put32(&mut b, 8, self.arch);
        put32(&mut b, 12, self.size);
        b[16..48].copy_from_slice(&self.sha256);
        b[48..112].copy_from_slice(&self.signature);
        b
    }

    /// Accepts only an image for `arch` that fits in a slot.
    pub fn decode(b: &[u8; SECTOR], arch: u32) -> Option<ImageHeader> {
        let h = ImageHeader {
            arch: get32(b, 8),
            size: get32(b, 12),
            sha256: b[16..48].try_into().ok()?,
            signature: b[48..112].try_into().ok()?,
        };
        (b.starts_with(IMAGE)
            && get32(b, 4) == VERSION
            && h.arch == arch
            && h.size > 0
            && h.size as usize <= MAX_IMAGE)
            .then_some(h)
    }

    /// What the signature covers.
    pub fn signed_message(&self) -> [u8; 55] {
        let mut m = [0; 55];
        m[..15].copy_from_slice(b"NEBULA-IMAGE-V1");
        put32(&mut m, 15, self.arch);
        put32(&mut m, 19, self.size);
        m[23..].copy_from_slice(&self.sha256);
        m
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoadError {
    /// Unreadable, wrong architecture or size, or the hash does not match.
    Damaged,
    /// A key is required and the image is not signed by it.
    BadSignature,
}

/// Read the image of `slot` into `out`; returns its length once the hash matches and,
/// if `key` is given, the signature does too.
pub fn load_slot(
    d: &mut impl Sectors,
    slot: usize,
    arch: u32,
    key: Option<&[u8; 32]>,
    out: &mut [u8],
) -> Result<usize, LoadError> {
    use LoadError::{BadSignature, Damaged};
    let mut b = [0u8; SECTOR];
    if !d.read(slot_start(slot), &mut b) {
        return Err(Damaged);
    }
    let h = ImageHeader::decode(&b, arch).ok_or(Damaged)?;
    // Checked before the image is read: the signature covers the header's hash.
    if let Some(key) = key
        && !ed25519::verify(key, &h.signed_message(), &h.signature)
    {
        return Err(BadSignature);
    }
    let size = h.size as usize;
    let out = out.get_mut(..size).ok_or(Damaged)?;
    for (i, chunk) in out.chunks_mut(SECTOR).enumerate() {
        if !d.read(slot_start(slot) + 1 + i as u64, &mut b) {
            return Err(Damaged);
        }
        chunk.copy_from_slice(&b[..chunk.len()]);
    }
    if sha256::digest(out) == h.sha256 {
        Ok(size)
    } else {
        Err(Damaged)
    }
}
