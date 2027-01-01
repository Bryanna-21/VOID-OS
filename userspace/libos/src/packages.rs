//! Looking at package files from a program that may read them.
use crate::package::{HEADER, Manifest};
use crate::{NAME_MAX, close, list, open, read};

/// The list the kernel keeps for Guardian.
const GUARD_LIST: &str = "sys/guard";

/// The header of the package in `path`.
pub fn manifest(fs: usize, path: &str) -> Option<Manifest> {
    let file = open(fs, path, 0);
    if file < 0 {
        return None;
    }
    let mut header = [0; HEADER];
    let got = read(file as usize, &mut header);
    close(file as usize);
    Manifest::parse(&header[..got.max(0) as usize])
}

/// Call `f` with the name of every file on every volume.
pub fn each_file(fs: usize, mut f: impl FnMut(&str)) {
    let mut name = [0; NAME_MAX];
    for i in 0.. {
        let len = list(fs, i, &mut name);
        if len <= 0 {
            break;
        }
        if let Ok(s) = core::str::from_utf8(&name[..len as usize]) {
            f(s);
        }
    }
}

/// What the permissions mean, one short line each.
pub fn describe_permissions(bits: u32) -> [Option<&'static str>; 3] {
    use crate::package::{PERM_DATA, PERM_FILES, PERM_NET};
    [
        (bits & PERM_DATA != 0).then_some("KEEP A FILE OF ITS OWN"),
        (bits & PERM_FILES != 0).then_some("READ AND CHANGE ALL FILES"),
        (bits & PERM_NET != 0).then_some("USE THE NETWORK"),
    ]
}

/// True if Guardian keeps the app of this name off the network. If the list cannot be
/// read, every app is.
pub fn blocked(fs: usize, name: &str) -> bool {
    let mut list = [0u8; 4096];
    let mut len = 0;
    let read = crate::io::read_file(fs, GUARD_LIST, |piece| {
        let n = piece.len().min(list.len() - len);
        list[len..len + n].copy_from_slice(&piece[..n]);
        len += n;
    });
    match read {
        Ok(()) => list[..len]
            .split(|&b| b == b'\n')
            .any(|n| n == name.as_bytes()),
        Err(e) => e != crate::E_NOENT,
    }
}
