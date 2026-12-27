//! The zip of everything needed to run a build: kernels, bootloaders, boot disks and the
//! tool that updates them. Written here because the project uses no outside crates.
use crate::{Arch, Result, built, image, read, root, sha256};
use std::path::Path;

/// 1 January 2026, so that the same files give the same zip.
const DOS_DATE: u16 = (2026 - 1980) << 9 | 1 << 5 | 1;

fn crc32(data: &[u8]) -> u32 {
    let mut table = [0u32; 256];
    for (n, entry) in table.iter_mut().enumerate() {
        *entry = (0..8).fold(n as u32, |c, _| (c >> 1) ^ (0xedb8_8320 * (c & 1)));
    }
    !data
        .iter()
        .fold(!0, |c, &b| (c >> 8) ^ table[usize::from((c as u8) ^ b)])
}

/// Bits go into bytes from the low end.
#[derive(Default)]
struct Bits {
    out: Vec<u8>,
    held: u32,
    count: u32,
}

impl Bits {
    fn put(&mut self, value: u32, bits: u32) {
        self.held |= value << self.count;
        self.count += bits;
        while self.count >= 8 {
            self.out.push(self.held as u8);
            self.held >>= 8;
            self.count -= 8;
        }
    }
    /// Huffman codes are written starting with their high bit.
    fn code(&mut self, code: u32, bits: u32) {
        self.put(code.reverse_bits() >> (32 - bits), bits);
    }
    /// A literal or length symbol in deflate's fixed code.
    fn symbol(&mut self, s: u32) {
        match s {
            0..=143 => self.code(0x30 + s, 8),
            144..=255 => self.code(0x190 + s - 144, 9),
            256..=279 => self.code(s - 256, 7),
            _ => self.code(0xc0 + s - 280, 8),
        }
    }
    fn finish(mut self) -> Vec<u8> {
        if self.count > 0 {
            self.out.push(self.held as u8);
        }
        self.out
    }
}

/// Raw deflate that only shortens runs of one byte. Boot disks are mostly zeros, and that
/// is all they need.
fn deflate(data: &[u8]) -> Vec<u8> {
    const BASE: [u16; 29] = [
        3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115,
        131, 163, 195, 227, 258,
    ];
    const EXTRA: [u8; 29] = [
        0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
    ];
    let mut bits = Bits::default();
    bits.put(1, 1); // the last block
    bits.put(1, 2); // fixed codes
    let mut at = 0;
    while at < data.len() {
        let run = match at.checked_sub(1).map(|before| data[before]) {
            Some(byte) => data[at..]
                .iter()
                .take(258)
                .take_while(|&&b| b == byte)
                .count(),
            None => 0,
        };
        if run < 3 {
            bits.symbol(u32::from(data[at]));
            at += 1;
            continue;
        }
        let i = BASE
            .iter()
            .rposition(|&b| usize::from(b) <= run)
            .unwrap_or(0);
        bits.symbol(257 + i as u32);
        bits.put((run - usize::from(BASE[i])) as u32, u32::from(EXTRA[i]));
        bits.code(0, 5); // distance 1
        at += run;
    }
    bits.symbol(256);
    bits.finish()
}

fn le16(out: &mut Vec<u8>, v: u16) {
    out.extend_from_slice(&v.to_le_bytes());
}
fn le32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}

/// A zip file of `(name, contents)`.
fn zip(files: &[(String, Vec<u8>)]) -> Result<Vec<u8>> {
    let small = |n: usize| u32::try_from(n).map_err(|_| "too large for a zip".to_string());
    let (mut out, mut directory) = (Vec::new(), Vec::new());
    for (name, data) in files {
        let packed = deflate(data);
        let (method, body) = if packed.len() < data.len() {
            (8, &packed)
        } else {
            (0, data)
        };
        let offset = small(out.len())?;
        // The fields that the two headers share.
        let mut shared = Vec::new();
        le16(&mut shared, 20); // version needed
        le16(&mut shared, 0); // flags
        le16(&mut shared, method);
        le16(&mut shared, 0); // time
        le16(&mut shared, DOS_DATE);
        le32(&mut shared, crc32(data));
        le32(&mut shared, small(body.len())?);
        le32(&mut shared, small(data.len())?);
        le16(&mut shared, name.len() as u16);
        le16(&mut shared, 0); // extra field

        le32(&mut out, 0x0403_4b50);
        out.extend_from_slice(&shared);
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(body);

        le32(&mut directory, 0x0201_4b50);
        le16(&mut directory, 20); // made by
        directory.extend_from_slice(&shared);
        le16(&mut directory, 0); // comment
        le16(&mut directory, 0); // disk
        le16(&mut directory, 0); // internal attributes
        le32(&mut directory, 0); // external attributes
        le32(&mut directory, offset);
        directory.extend_from_slice(name.as_bytes());
    }
    let start = small(out.len())?;
    let count = u16::try_from(files.len()).map_err(|_| "too many files for a zip")?;
    out.extend_from_slice(&directory);
    le32(&mut out, 0x0605_4b50);
    le16(&mut out, 0);
    le16(&mut out, 0);
    le16(&mut out, count);
    le16(&mut out, count);
    le32(&mut out, small(directory.len())?);
    le32(&mut out, start);
    le16(&mut out, 0);
    Ok(out)
}

/// Build the release zip from `dist/`. With `key`, the disks are signed, which a loader
/// built with that key's public half requires.
pub fn write(path: &Path, key: Option<&Path>) -> Result<()> {
    let mut files = Vec::new();
    for arch in Arch::ALL {
        let kernel = built(arch, arch.kernel())?;
        let disk = image::create(arch, &kernel, key)?;
        let name = arch.name();
        files.push((format!("nebula-kernel-{name}"), kernel));
        files.push((format!("nebula-boot-{name}"), built(arch, "Boot")?));
        files.push((format!("nebula-{name}.img"), disk));
    }
    for extra in ["tools/mkboot.py", "LICENSE"] {
        let file = extra.rsplit('/').next().unwrap_or(extra);
        files.push((file.into(), read(&root().join(extra))?));
    }
    let sums: String = files
        .iter()
        .map(|(name, data)| {
            let hex: String = sha256::digest(data)
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect();
            format!("{hex}  {name}\n")
        })
        .collect();
    files.push(("SHA256SUMS".into(), sums.into_bytes()));
    std::fs::write(path, zip(&files)?).map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    #[test]
    fn crc_of_the_standard_check_string() {
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
        assert_eq!(crc32(b""), 0);
    }

    /// Python's zip reader, an independent one, must get every byte back.
    #[test]
    fn another_program_reads_the_zip() {
        let mut noise = 1u32;
        let mixed: Vec<u8> = (0..70_000)
            .map(|n| {
                noise = noise.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                // Stretches of noise between runs of every short length and long ones.
                match n / 1000 % 3 {
                    0 => (noise >> 16) as u8,
                    1 => (n / (n / 3000 % 9 + 1)) as u8,
                    _ => 0,
                }
            })
            .collect();
        let mut files = vec![
            ("empty".to_string(), Vec::new()),
            ("mixed".to_string(), mixed),
            ("zeros".to_string(), vec![0; 1 << 20]),
        ];
        // Every run length around the limits of the length codes.
        for n in 1..600 {
            files.push((format!("run{n}"), vec![0xaa; n]));
        }
        let dir = std::env::temp_dir().join(format!("nebula-zip-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let archive = dir.join("t.zip");
        let packed = zip(&files).unwrap();
        assert!(packed.len() < 200_000, "runs were not shortened");
        std::fs::write(&archive, packed).unwrap();
        let out = dir.join("out");
        let script = "import sys,zipfile; z=zipfile.ZipFile(sys.argv[1]); \
                      sys.exit(1) if z.testzip() else z.extractall(sys.argv[2])";
        let python = if cfg!(windows) { "python" } else { "python3" };
        let status = Command::new(python)
            .args(["-I", "-c", script])
            .args([&archive, &out])
            .status()
            .expect("Python 3 is needed for this test");
        assert!(status.success());
        for (name, data) in &files {
            assert_eq!(&std::fs::read(out.join(name)).unwrap(), data, "{name}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
