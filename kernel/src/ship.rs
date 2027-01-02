//! What a shipped phone needs: erasing everything the user made, and installing a newer
//! kernel into the other boot slot. Every call holds the kernel lock.
use crate::fs::storage;
use alloc::vec::Vec;
use nebula_core::abi::ERASE_MARK;
use nebula_core::bootfmt::{self, Control, ImageHeader, SECTOR, Sectors, Slot};
use nebula_core::error::{KernelError, Result};
use nebula_core::{ed25519, sha256};
use nebula_fs::NAME_MAX;

/// The key update images must be signed with: the same one the bootloader was given.
const KEY: Option<[u8; 32]> = match option_env!("NEBULA_BOOT_PUBKEY") {
    Some(hex) if !hex.is_empty() => Some(crate::apps::parse_key(hex.as_bytes())),
    _ => None,
};

#[cfg(target_arch = "aarch64")]
const ARCH: u32 = bootfmt::ARCH_AARCH64;
#[cfg(target_arch = "arm")]
const ARCH: u32 = bootfmt::ARCH_ARMV7;

/// Where an update is looked for, in order.
const SOURCES: [&[u8]; 2] = [b"mnt/disk1/update.void", b"home/update.void"];

/// Ask for everything to be erased at the next start. Nothing is erased yet, so a power
/// cut from here on still ends in a complete erase.
pub fn request_erase() -> Result<()> {
    let fs = storage::fs();
    if fs.lookup(ERASE_MARK).is_err() {
        fs.create(ERASE_MARK)?;
    }
    Ok(fs.flush()?)
}

/// If an erase was asked for, remove every file on the system's own volume. Mounted
/// disks are not touched. Contents are overwritten first, which does not guarantee that
/// flash storage has forgotten them.
pub fn erase_if_asked() -> Result<()> {
    let fs = storage::fs();
    if fs.lookup(ERASE_MARK).is_err() {
        return Ok(());
    }
    kprintln!("erase: removing everything");
    let mut removed = 0;
    // Directories can only go once they are empty, so pass again while that helps.
    loop {
        let mut names: Vec<([u8; NAME_MAX], usize)> = Vec::new();
        let mut name = [0; NAME_MAX];
        let mut i = 0;
        while let Ok(len) = fs.list(i, &mut name) {
            i += 1;
            let n = &name[..len];
            if !n.starts_with(b"mnt/") && n != ERASE_MARK {
                names.try_reserve(1).map_err(|_| KernelError::NoMemory)?;
                names.push((name, len));
            }
        }
        let before = removed;
        for (name, len) in &names {
            let n = &name[..*len];
            overwrite(n);
            removed += usize::from(fs.remove(n).is_ok());
        }
        if names.is_empty() {
            break;
        }
        if removed == before {
            return Err(KernelError::Io);
        }
    }
    fs.remove(ERASE_MARK)?;
    fs.flush()?;
    kprintln!("erase: done, {removed} removed");
    Ok(())
}

fn overwrite(name: &[u8]) {
    let fs = storage::fs();
    let Ok(file) = fs.lookup(name) else {
        return;
    };
    let Ok(size) = fs.size(file) else {
        return;
    };
    let zeros = [0u8; SECTOR];
    let mut at = 0;
    while at < size {
        let n = (size - at).min(SECTOR as u64) as usize;
        if fs.write(file, at, &zeros[..n]).is_err() {
            return;
        }
        at += n as u64;
    }
}

/// An update file: one header sector, then the kernel image.
fn read_update() -> Result<(ImageHeader, Vec<u8>)> {
    let fs = storage::fs();
    let file = SOURCES
        .iter()
        .find_map(|name| fs.lookup(name).ok())
        .ok_or(KernelError::NotFound)?;
    let size = fs.size(file)?;
    if size <= SECTOR as u64 || size > (SECTOR + bootfmt::MAX_IMAGE) as u64 {
        return Err(KernelError::NotExecutable);
    }
    let mut head = [0; SECTOR];
    if fs.read(file, 0, &mut head)? != SECTOR {
        return Err(KernelError::Io);
    }
    let header = ImageHeader::decode(&head, ARCH).ok_or(KernelError::NotExecutable)?;
    if u64::from(header.size) != size - SECTOR as u64 {
        return Err(KernelError::NotExecutable);
    }
    if let Some(key) = KEY
        && !ed25519::verify(&key, &header.signed_message(), &header.signature)
    {
        return Err(KernelError::Permission);
    }
    let mut image = Vec::new();
    image
        .try_reserve_exact(header.size as usize)
        .map_err(|_| KernelError::NoMemory)?;
    image.resize(header.size as usize, 0);
    if fs.read(file, SECTOR as u64, &mut image)? != image.len() {
        return Err(KernelError::Io);
    }
    if sha256::digest(&image) != header.sha256 {
        return Err(KernelError::NotExecutable);
    }
    Ok((header, image))
}

/// Write the update to the slot that is not running and make it the next one tried.
/// Returns that slot. The running slot is kept, and is used again if the new one never
/// starts.
pub fn update() -> Result<usize> {
    let disk = storage::boot_disk().ok_or(KernelError::Io)?;
    let mut control = Control::load(disk).ok_or(KernelError::Io)?;
    let running = control.last as usize;
    // Only a slot that has proved itself may be the one to fall back to.
    if !control.slots[running].successful {
        return Err(KernelError::Again);
    }
    let (header, image) = read_update()?;
    let spare = 1 - running;
    // Disabled first, so that a half-written image is never tried.
    control.slots[spare] = Slot::default();
    if !control.store(disk) {
        return Err(KernelError::Io);
    }
    let start = bootfmt::slot_start(spare);
    let mut sector = header.encode();
    if !Sectors::write(disk, start, &sector) {
        return Err(KernelError::Io);
    }
    for (i, chunk) in image.chunks(SECTOR).enumerate() {
        sector = [0; SECTOR];
        sector[..chunk.len()].copy_from_slice(chunk);
        if !Sectors::write(disk, start + 1 + i as u64, &sector) {
            return Err(KernelError::Io);
        }
    }
    control.slots[running].priority = 1;
    control.slots[spare] = Slot {
        priority: 2,
        tries: 3,
        successful: false,
    };
    if !control.store(disk) {
        return Err(KernelError::Io);
    }
    kprintln!(
        "update: written to slot {}, used at the next start",
        bootfmt::slot_name(spare)
    );
    Ok(spare)
}
