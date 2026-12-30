//! Boot disks, in the format the loader and kernel define (`kernel/src/bootfmt.rs`, used
//! here as it is). `tools/mkboot.py` also updates and reads them.
use crate::{Arch, Result};
use std::ffi::OsStr;
use std::io::Write;
use std::path::Path;
use std::process::Command;

use crate::{bootfmt, ed25519, sha256};

use bootfmt::{Control, ImageHeader, SECTOR, Sectors, Slot};

const TRIES: u8 = 3;
/// What an Ed25519 public key in DER form starts with.
const DER_PREFIX: [u8; 12] = [
    0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x03, 0x21, 0x00,
];

struct Disk(Vec<u8>);

impl Sectors for Disk {
    fn read(&mut self, n: u64, buf: &mut [u8; SECTOR]) -> bool {
        let at = n as usize * SECTOR;
        let Some(found) = self.0.get(at..at + SECTOR) else {
            return false;
        };
        buf.copy_from_slice(found);
        true
    }
    fn write(&mut self, n: u64, buf: &[u8; SECTOR]) -> bool {
        let at = n as usize * SECTOR;
        let Some(place) = self.0.get_mut(at..at + SECTOR) else {
            return false;
        };
        place.copy_from_slice(buf);
        true
    }
}

fn openssl(args: &[&OsStr]) -> Result<Vec<u8>> {
    let out = Command::new("openssl")
        .args(args)
        .output()
        .map_err(|e| format!("signing needs the openssl command: {e}"))?;
    if !out.status.success() {
        let why = String::from_utf8_lossy(&out.stderr);
        return Err(format!("openssl failed: {}", why.trim()));
    }
    Ok(out.stdout)
}

/// The public half of an Ed25519 private key.
pub fn public_key(key: &Path) -> Result<[u8; 32]> {
    let word = OsStr::new;
    let der = openssl(&[
        word("pkey"),
        word("-in"),
        key.as_os_str(),
        word("-pubout"),
        word("-outform"),
        word("DER"),
    ])?;
    der.strip_prefix(&DER_PREFIX)
        .and_then(|k| k.try_into().ok())
        .ok_or(format!("{}: not an Ed25519 private key", key.display()))
}

/// Sign with openssl, then check the result with the loader's own code.
pub fn sign(key: &Path, message: &[u8]) -> Result<[u8; 64]> {
    let word = OsStr::new;
    let public = public_key(key)?;
    let file = std::env::temp_dir().join(format!("nebula-sign-{}", std::process::id()));
    std::fs::write(&file, message).map_err(|e| e.to_string())?;
    let signed = openssl(&[
        word("pkeyutl"),
        word("-sign"),
        word("-rawin"),
        word("-inkey"),
        key.as_os_str(),
        word("-in"),
        file.as_os_str(),
    ]);
    let _ = std::fs::remove_file(&file);
    let signature: [u8; 64] = signed?
        .try_into()
        .map_err(|_| "openssl made a signature of the wrong length")?;
    if !ed25519::verify(&public, message, &signature) {
        return Err("the loader would reject this signature".into());
    }
    Ok(signature)
}

/// A new boot disk with `kernel` in slot A, signed if `key` is given.
pub fn create(arch: Arch, kernel: &[u8], key: Option<&Path>) -> Result<Vec<u8>> {
    if kernel.is_empty() || kernel.len() > bootfmt::MAX_IMAGE {
        return Err(format!(
            "a kernel of {} bytes does not fit a slot",
            kernel.len()
        ));
    }
    let arch = match arch {
        Arch::Aarch64 => bootfmt::ARCH_AARCH64,
        Arch::Armv7 => bootfmt::ARCH_ARMV7,
    };
    let mut header = ImageHeader {
        arch,
        size: kernel.len() as u32,
        sha256: sha256::digest(kernel),
        signature: [0; 64],
    };
    if let Some(key) = key {
        header.signature = sign(key, &header.signed_message())?;
    }

    let mut disk = Disk(vec![
        0;
        bootfmt::slot_start(bootfmt::SLOTS) as usize * SECTOR
    ]);
    disk.0[..4].copy_from_slice(b"NBBD");
    disk.0[4..8].copy_from_slice(&1u32.to_le_bytes());
    let start = bootfmt::slot_start(0) as usize * SECTOR;
    disk.0[start..][..SECTOR].copy_from_slice(&header.encode());
    disk.0[start + SECTOR..][..kernel.len()].copy_from_slice(kernel);
    let mut control = Control {
        sequence: 0,
        slots: [
            Slot {
                priority: 1,
                tries: TRIES,
                successful: false,
            },
            Slot::default(),
        ],
        last: 0,
    };
    if !control.store(&mut disk) {
        return Err("internal error: the control block did not fit".into());
    }
    Ok(disk.0)
}

/// Write a new disk; an existing one may hold slots that matter, so it is left alone.
pub fn save(path: &Path, disk: &[u8]) -> Result<()> {
    let name = path.display();
    let mut file = std::fs::File::options()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|e| format!("{name}: {e}"))?;
    file.write_all(disk).map_err(|e| format!("{name}: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_disk_boots_its_kernel_from_slot_a() {
        let kernel: Vec<u8> = (0..1000u32).map(|n| n as u8).collect();
        for arch in Arch::ALL {
            let mut disk = Disk(create(arch, &kernel, None).unwrap());
            assert!(bootfmt::is_boot_disk(disk.0[..SECTOR].try_into().unwrap()));
            let mut control = Control::load(&mut disk).unwrap();
            assert_eq!(control.choose(), Some(0));
            let number = match arch {
                Arch::Aarch64 => bootfmt::ARCH_AARCH64,
                Arch::Armv7 => bootfmt::ARCH_ARMV7,
            };
            let mut out = vec![0; bootfmt::MAX_IMAGE];
            let n = bootfmt::load_slot(&mut disk, 0, number, None, &mut out).unwrap();
            assert_eq!(out[..n], kernel[..]);
        }
    }

    #[test]
    fn kernels_that_do_not_fit_are_refused() {
        assert!(create(Arch::Aarch64, &[], None).is_err());
        assert!(create(Arch::Aarch64, &vec![0; bootfmt::MAX_IMAGE + 1], None).is_err());
    }
}
