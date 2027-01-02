//! The application package (`.vpk`): a fixed header naming the app and what it may touch,
//! the program's SHA-256, an Ed25519 signature over both, and then the program. The kernel,
//! `libos` and the build tool share this file.

pub const MAGIC: [u8; 4] = *b"VPK1";
/// Bytes before the program.
pub const HEADER: usize = 148;
/// Bytes the signature covers: everything before it.
pub const SIGNED: usize = 84;
/// Longest program a package may carry.
pub const MAX_PROGRAM: usize = 1 << 20;
/// Most packages that can be installed at once: what the home screen has room for.
pub const MAX_INSTALLED: usize = 4;

/// Where installed packages live. Only the kernel writes there.
pub const DIR: &str = "sys/pkg/";
/// Where an app's own file lives.
pub const DATA_DIR: &str = "data/";

pub const ARCH_AARCH64: u32 = 1;
pub const ARCH_ARMV7: u32 = 2;

/// The app keeps one file of its own, `data/<name>`.
pub const PERM_DATA: u32 = 1;
/// The app may read and change every file outside `sys/`.
pub const PERM_FILES: u32 = 2;
/// The app may use the network.
pub const PERM_NET: u32 = 4;
/// Part of the system: the launcher gives it what the system app of its name needs. Only
/// packages built into the kernel, or signed with its key, may carry it.
pub const PERM_SYSTEM: u32 = 8;
const PERMS: u32 = PERM_DATA | PERM_FILES | PERM_NET | PERM_SYSTEM;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Manifest {
    pub arch: u32,
    /// From 1; an installed app is never replaced by a lower one.
    pub version: u32,
    pub permissions: u32,
    /// Icon colour, 0x00RRGGBB.
    pub colour: u32,
    /// Length of the program.
    pub size: u32,
    name: [u8; 16],
    label: [u8; 12],
    pub sha256: [u8; 32],
}

fn text(field: &[u8]) -> &str {
    let len = field.iter().position(|&b| b == 0).unwrap_or(field.len());
    core::str::from_utf8(&field[..len]).unwrap_or("")
}

/// The text padded with zeros, if it has 1 to `N - 1` bytes that are all `allowed`.
fn field<const N: usize>(s: &str, allowed: fn(u8) -> bool) -> Option<[u8; N]> {
    if s.is_empty() || s.len() >= N || !s.bytes().all(allowed) {
        return None;
    }
    let mut out = [0; N];
    out[..s.len()].copy_from_slice(s.as_bytes());
    Some(out)
}

/// A name goes into file paths, so it is kept to letters, digits and `-`.
pub fn valid_name(name: &str) -> bool {
    field::<16>(name, name_byte).is_some()
}

fn name_byte(b: u8) -> bool {
    b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'
}

fn label_byte(b: u8) -> bool {
    b.is_ascii_uppercase() || b.is_ascii_digit() || b == b' ' || b == b'-'
}

impl Manifest {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        arch: u32,
        name: &str,
        label: &str,
        version: u32,
        permissions: u32,
        colour: u32,
        size: usize,
        sha256: [u8; 32],
    ) -> Option<Manifest> {
        let m = Manifest {
            arch,
            version,
            permissions,
            colour,
            size: u32::try_from(size).ok()?,
            name: field(name, name_byte)?,
            label: field(label, label_byte)?,
            sha256,
        };
        m.sensible().then_some(m)
    }

    fn sensible(&self) -> bool {
        matches!(self.arch, ARCH_AARCH64 | ARCH_ARMV7)
            && self.version >= 1
            && self.permissions & !PERMS == 0
            && self.colour <= 0x00ff_ffff
            && self.size >= 1
            && self.size as usize <= MAX_PROGRAM
    }

    /// One of the apps the system comes with, or a newer version of one.
    pub fn is_system(&self) -> bool {
        self.permissions & PERM_SYSTEM != 0
    }

    pub fn name(&self) -> &str {
        text(&self.name)
    }

    pub fn label(&self) -> &str {
        text(&self.label)
    }

    /// The header with an all-zero signature.
    pub fn encode(&self) -> [u8; HEADER] {
        let mut h = [0; HEADER];
        h[..4].copy_from_slice(&MAGIC);
        let words = [
            self.arch,
            self.version,
            self.permissions,
            self.colour,
            self.size,
        ];
        for (i, w) in words.iter().enumerate() {
            h[4 + i * 4..8 + i * 4].copy_from_slice(&w.to_le_bytes());
        }
        h[24..40].copy_from_slice(&self.name);
        h[40..52].copy_from_slice(&self.label);
        h[52..SIGNED].copy_from_slice(&self.sha256);
        h
    }

    /// Read a header. `None` unless every field is in range; the program that follows and
    /// the signature are for the caller to check.
    pub fn parse(bytes: &[u8]) -> Option<Manifest> {
        let h: &[u8; HEADER] = bytes.get(..HEADER)?.try_into().ok()?;
        if h[..4] != MAGIC {
            return None;
        }
        let word = |at: usize| u32::from_le_bytes([h[at], h[at + 1], h[at + 2], h[at + 3]]);
        let mut name = [0; 16];
        name.copy_from_slice(&h[24..40]);
        let mut label = [0; 12];
        label.copy_from_slice(&h[40..52]);
        let mut sha256 = [0; 32];
        sha256.copy_from_slice(&h[52..SIGNED]);
        let m = Manifest {
            arch: word(4),
            version: word(8),
            permissions: word(12),
            colour: word(16),
            size: word(20),
            name,
            label,
            sha256,
        };
        // The padded fields must be exactly what `new` would have written.
        let exact = field::<16>(m.name(), name_byte) == Some(name)
            && field::<12>(m.label(), label_byte) == Some(label);
        (exact && m.sensible()).then_some(m)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Manifest {
        Manifest::new(
            ARCH_AARCH64,
            "dice",
            "DICE",
            3,
            PERM_DATA,
            0x00ff_8800,
            10,
            [7; 32],
        )
        .unwrap()
    }

    #[test]
    fn a_header_reads_back() {
        let h = sample().encode();
        let m = Manifest::parse(&h).unwrap();
        assert_eq!(m, sample());
        assert_eq!((m.name(), m.label(), m.version), ("dice", "DICE", 3));
    }

    #[test]
    fn names_that_could_leave_their_folder_are_refused() {
        for bad in ["", "..", "a/b", "A", "a b", "sixteen-letters-"] {
            assert!(!valid_name(bad), "{bad:?}");
        }
        assert!(valid_name("fifteen-letters"));
    }

    #[test]
    fn damaged_headers_are_refused() {
        let good = sample().encode();
        assert!(Manifest::parse(&good[..HEADER - 1]).is_none());
        // Magic, processor, version, permissions, size, name and label.
        for (at, value) in [
            (0, b'X'),
            (4, 9),
            (8, 0),
            (12, 16),
            (22, 0x20),
            (24, b'/'),
            (38, b'a'),
        ] {
            let mut bad = good;
            bad[at] = value;
            if at == 8 {
                bad[8..12].fill(0);
            }
            assert!(Manifest::parse(&bad).is_none(), "byte {at}");
        }
    }
}
