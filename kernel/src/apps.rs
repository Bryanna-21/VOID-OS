//! Installing, checking and removing application packages.
use crate::arch;
use crate::fs::storage;
use alloc::format;
use alloc::vec::Vec;
use nebula_core::abi::{GUARD_ALLOW, GUARD_BLOCK, GUARD_LIST, GUARD_VERIFY};
use nebula_core::error::{KernelError, Result};
use nebula_core::package::{self, HEADER, Manifest};
use nebula_core::{ed25519, elf, sha256};
use nebula_fs::NAME_MAX;

/// The key packages must be signed with, fixed when the kernel is built. Without one,
/// packages are only checked for damage.
const KEY: Option<[u8; 32]> = match option_env!("VOID_PACKAGE_KEY") {
    Some(hex) if !hex.is_empty() => Some(parse_key(hex.as_bytes())),
    _ => None,
};

/// A malformed key stops the build: it must never silently mean "no key".
pub const fn parse_key(hex: &[u8]) -> [u8; 32] {
    const fn nibble(c: u8) -> u8 {
        match c {
            b'0'..=b'9' => c - b'0',
            b'a'..=b'f' => c - b'a' + 10,
            _ => panic!("VOID_PACKAGE_KEY must be lower-case hex"),
        }
    }
    assert!(hex.len() == 64, "VOID_PACKAGE_KEY must be 64 hex digits");
    let mut key = [0; 32];
    let mut i = 0;
    while i < 32 {
        key[i] = nibble(hex[2 * i]) << 4 | nibble(hex[2 * i + 1]);
        i += 1;
    }
    key
}

macro_rules! bundled {
    ($($name:literal),*) => {
        [$(include_bytes!(concat!(env!("OUT_DIR"), "/", $name, ".vpk")).as_slice()),*]
    };
}

/// The launcher and the system's apps, as packages built into the kernel. Being part of
/// the kernel image is what makes them trusted.
static BUNDLED: [&[u8]; 15] = bundled!(
    "launcher",
    "about",
    "files",
    "calc",
    "paint",
    "notes",
    "clock",
    "settings",
    "system",
    "bridgeline",
    "store",
    "guardian",
    "phone",
    "messages",
    "contacts"
);

/// Put the system's packages where installed apps live. A newer version that was installed
/// since, and still passes its checks, is kept.
pub fn preinstall() -> Result<()> {
    let fs = storage::fs();
    for image in BUNDLED {
        let m = Manifest::parse(image).ok_or(KernelError::NotExecutable)?;
        let path = format!("{}{}", package::DIR, m.name());
        let old = read_file(path.as_bytes(), HEADER + package::MAX_PROGRAM).ok();
        if let Some(old) = &old
            && (old.as_slice() == image
                || verify(old).is_ok_and(|o| o.is_system() && o.version > m.version))
        {
            continue;
        }
        let file = fs.create(path.as_bytes())?;
        fs.truncate(file)?;
        if fs.write(file, 0, image)? != image.len() {
            return Err(KernelError::NoSpace);
        }
        // Where this app was before it was a package.
        remove_if_there(format!("sys/{}", m.name()).as_bytes())?;
    }
    fs.flush()?;
    Ok(())
}

/// The name belongs to one of the system's own apps.
fn system_name(name: &str) -> bool {
    BUNDLED
        .iter()
        .any(|b| Manifest::parse(b).is_some_and(|m| m.name() == name))
}

pub const fn checks_signatures() -> bool {
    KEY.is_some()
}

/// The manifest of a whole package, if the package may run here: undamaged, for this
/// processor and, when the kernel has a key, signed with it.
pub fn verify(image: &[u8]) -> Result<Manifest> {
    let m = Manifest::parse(image).ok_or(KernelError::NotExecutable)?;
    let arch = if arch::ELF_CLASS64 {
        package::ARCH_AARCH64
    } else {
        package::ARCH_ARMV7
    };
    let program = &image[HEADER..];
    if m.arch != arch || program.len() != m.size as usize || sha256::digest(program) != m.sha256 {
        return Err(KernelError::NotExecutable);
    }
    if let Some(key) = KEY
        && !BUNDLED.contains(&image)
    {
        let mut signature = [0; 64];
        signature.copy_from_slice(&image[package::SIGNED..HEADER]);
        if !ed25519::verify(&key, &image[..package::SIGNED], &signature) {
            return Err(KernelError::Permission);
        }
    }
    Ok(m)
}

fn read_file(path: &[u8], limit: usize) -> Result<Vec<u8>> {
    let fs = storage::fs();
    let file = fs.lookup(path)?;
    let size = fs.size(file)? as usize;
    if size > limit {
        return Err(KernelError::NotExecutable);
    }
    let mut data = Vec::new();
    data.try_reserve_exact(size)
        .map_err(|_| KernelError::NoMemory)?;
    data.resize(size, 0);
    if fs.read(file, 0, &mut data)? != size {
        return Err(KernelError::Io);
    }
    Ok(data)
}

/// The version of the installed package at `path`, if there is one.
fn installed_version(path: &[u8]) -> Result<Option<u32>> {
    let fs = storage::fs();
    let file = match fs.lookup(path) {
        Ok(f) => f,
        Err(nebula_fs::FsError::NotFound) => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let mut header = [0; HEADER];
    fs.read(file, 0, &mut header)?;
    // A damaged one may be replaced by any version.
    Ok(Manifest::parse(&header).map(|m| m.version))
}

fn installed_count() -> usize {
    let fs = storage::fs();
    let mut name = [0; NAME_MAX];
    let mut count = 0;
    let mut i = 0;
    while let Ok(len) = fs.list(i, &mut name) {
        if len == 0 {
            break;
        }
        let n = &name[..len];
        if n.starts_with(package::DIR.as_bytes())
            && !n.ends_with(b".new")
            && !core::str::from_utf8(&n[package::DIR.len()..]).is_ok_and(system_name)
        {
            count += 1;
        }
        i += 1;
    }
    count
}

fn remove_if_there(path: &[u8]) -> Result<()> {
    match storage::fs().remove(path) {
        Ok(()) | Err(nebula_fs::FsError::NotFound) => Ok(()),
        Err(e) => Err(e.into()),
    }
}

/// Install, or update, from the package file at `from`.
pub fn install(from: &[u8]) -> Result<()> {
    let image = read_file(from, HEADER + package::MAX_PROGRAM)?;
    let m = verify(&image)?;
    // Without a key nothing proves where a system app came from, and an ordinary package
    // may not take a system app's place.
    if (m.is_system() && KEY.is_none() && !BUNDLED.contains(&image.as_slice()))
        || (!m.is_system() && system_name(m.name()))
    {
        return Err(KernelError::Permission);
    }
    elf::parse(
        &image[HEADER..],
        arch::ELF_CLASS64,
        arch::ELF_MACHINE,
        arch::USER_BASE,
        arch::USER_HEAP,
    )
    .map_err(|_| KernelError::NotExecutable)?;

    let path = format!("{}{}", package::DIR, m.name());
    let new = format!("{path}.new");
    let old = installed_version(path.as_bytes())?;
    match old {
        Some(v) if v > m.version => return Err(KernelError::Outdated),
        None if !m.is_system() && installed_count() >= package::MAX_INSTALLED => {
            return Err(KernelError::NoSpace);
        }
        _ => {}
    }
    // Written beside the old one first, so that running out of room loses nothing.
    remove_if_there(new.as_bytes())?;
    let fs = storage::fs();
    let file = fs.create(new.as_bytes())?;
    if !matches!(fs.write(file, 0, &image), Ok(n) if n == image.len()) {
        remove_if_there(new.as_bytes())?;
        return Err(KernelError::NoSpace);
    }
    remove_if_there(path.as_bytes())?;
    fs.rename(new.as_bytes(), path.as_bytes())?;
    fs.flush()?;
    kprintln!("apps: installed {} version {}", m.name(), m.version);
    Ok(())
}

/// Remove an installed package and the file it kept.
pub fn uninstall(name: &[u8]) -> Result<()> {
    let name = core::str::from_utf8(name).map_err(|_| KernelError::Invalid)?;
    if !package::valid_name(name) {
        return Err(KernelError::Invalid);
    }
    // The system's own apps cannot be taken away.
    if system_name(name) {
        return Err(KernelError::Permission);
    }
    let fs = storage::fs();
    fs.remove(format!("{}{name}", package::DIR).as_bytes())?;
    remove_if_there(format!("{}{name}", package::DATA_DIR).as_bytes())?;
    // A later app of the same name starts with no decision made about it.
    set_blocked(name, false)?;
    fs.flush()?;
    kprintln!("apps: removed {name}");
    Ok(())
}

/// Rewrite the list of apps kept off the network with `name` on it or not.
fn set_blocked(name: &str, blocked: bool) -> Result<()> {
    let fs = storage::fs();
    let mut list = match read_file(GUARD_LIST, 4096) {
        Ok(list) => list,
        Err(KernelError::NotFound) => Vec::new(),
        Err(e) => return Err(e),
    };
    let listed = list.split(|&b| b == b'\n').any(|n| n == name.as_bytes());
    if listed == blocked {
        return Ok(());
    }
    if blocked {
        list.extend_from_slice(name.as_bytes());
        list.push(b'\n');
    } else {
        list = list
            .split(|&b| b == b'\n')
            .filter(|n| !n.is_empty() && *n != name.as_bytes())
            .flat_map(|n| n.iter().copied().chain(*b"\n"))
            .collect();
    }
    if list.len() > 4096 {
        return Err(KernelError::NoSpace);
    }
    let file = fs.create(GUARD_LIST)?;
    fs.truncate(file)?;
    if fs.write(file, 0, &list)? != list.len() {
        return Err(KernelError::NoSpace);
    }
    Ok(())
}

/// What the Guardian app may ask for. See `GUARD_*`.
pub fn guard(what: usize, name: &[u8]) -> Result<()> {
    let name = core::str::from_utf8(name).map_err(|_| KernelError::Invalid)?;
    if !package::valid_name(name) {
        return Err(KernelError::Invalid);
    }
    match what {
        GUARD_VERIFY => {
            let path = format!("{}{name}", package::DIR);
            let image = read_file(path.as_bytes(), HEADER + package::MAX_PROGRAM)?;
            verify(&image).map(drop)
        }
        GUARD_BLOCK | GUARD_ALLOW => {
            set_blocked(name, what == GUARD_BLOCK)?;
            storage::fs().flush()?;
            Ok(())
        }
        _ => Err(KernelError::Invalid),
    }
}
