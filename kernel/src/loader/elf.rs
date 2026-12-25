//! Bounded parser for little-endian static ELF executables (32 and 64 bit).

pub const MAX_SEGMENTS: usize = 8;
const PAGE: u64 = 4096;

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum ElfError {
    Truncated,
    BadMagic,
    WrongTarget,
    BadSegment,
    TooMany,
    BadEntry,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Segment {
    pub vaddr: u64,
    pub mem_size: u64,
    pub offset: u64,
    pub file_size: u64,
    pub write: bool,
    pub exec: bool,
}

#[derive(Debug)]
pub struct Image {
    pub entry: u64,
    pub segments: [Segment; MAX_SEGMENTS],
    pub count: usize,
}

fn le(b: &[u8], off: u64, n: usize) -> Result<u64, ElfError> {
    let off = usize::try_from(off).map_err(|_| ElfError::Truncated)?;
    let s = off
        .checked_add(n)
        .and_then(|e| b.get(off..e))
        .ok_or(ElfError::Truncated)?;
    Ok(s.iter().rev().fold(0, |v, &c| v << 8 | c as u64))
}

/// `class64` and `machine` select the target; every loadable byte must fall inside
/// `lo..hi`. Writable+executable segments and segments sharing a page are refused.
pub fn parse(b: &[u8], class64: bool, machine: u16, lo: u64, hi: u64) -> Result<Image, ElfError> {
    if b.get(..4) != Some(b"\x7fELF") {
        return Err(ElfError::BadMagic);
    }
    let class = if class64 { 2 } else { 1 };
    if le(b, 4, 1)? != class
        || le(b, 5, 1)? != 1
        || le(b, 16, 2)? != 2
        || le(b, 18, 2)? != machine as u64
    {
        return Err(ElfError::WrongTarget);
    }
    let w = if class64 { 8 } else { 4 };
    let entry = le(b, 24, w)?;
    let phoff = le(b, if class64 { 32 } else { 28 }, w)?;
    let phentsize = le(b, if class64 { 54 } else { 42 }, 2)?;
    let phnum = le(b, if class64 { 56 } else { 44 }, 2)?;
    if phentsize < if class64 { 56 } else { 32 } || phnum > 64 {
        return Err(ElfError::BadSegment);
    }
    let mut img = Image {
        entry,
        segments: [Segment::default(); MAX_SEGMENTS],
        count: 0,
    };
    for i in 0..phnum {
        let p = phoff
            .checked_add(i * phentsize)
            .ok_or(ElfError::Truncated)?;
        if le(b, p, 4)? != 1 {
            continue; // not PT_LOAD
        }
        let at = |o64: u64, o32: u64| le(b, p + if class64 { o64 } else { o32 }, w);
        let flags = le(b, p + if class64 { 4 } else { 24 }, 4)?;
        let s = Segment {
            offset: at(8, 4)?,
            vaddr: at(16, 8)?,
            file_size: at(32, 16)?,
            mem_size: at(40, 20)?,
            write: flags & 2 != 0,
            exec: flags & 1 != 0,
        };
        if s.mem_size == 0 {
            continue;
        }
        let end = s
            .vaddr
            .checked_add(s.mem_size)
            .ok_or(ElfError::BadSegment)?;
        let fend = s
            .offset
            .checked_add(s.file_size)
            .ok_or(ElfError::BadSegment)?;
        if s.vaddr < lo
            || end > hi
            || s.file_size > s.mem_size
            || fend > b.len() as u64
            || (s.write && s.exec)
        {
            return Err(ElfError::BadSegment);
        }
        let pages = |s: &Segment| (s.vaddr / PAGE, (s.vaddr + s.mem_size).div_ceil(PAGE));
        for o in &img.segments[..img.count] {
            let ((a0, a1), (b0, b1)) = (pages(&s), pages(o));
            if a0 < b1 && b0 < a1 {
                return Err(ElfError::BadSegment);
            }
        }
        if img.count == MAX_SEGMENTS {
            return Err(ElfError::TooMany);
        }
        img.segments[img.count] = s;
        img.count += 1;
    }
    let ok = img.segments[..img.count]
        .iter()
        .any(|s| s.exec && entry >= s.vaddr && entry < s.vaddr + s.mem_size);
    if ok { Ok(img) } else { Err(ElfError::BadEntry) }
}
