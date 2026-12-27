//! The device tree the loader is handed: finding it safely, and making sure the kernel
//! will not be copied over anything it needs.
use crate::fdt::{self, BootInfo};
use core::ops::Range;

/// Device trees larger than this are not believed.
const MAX_SIZE: usize = 2 << 20;
const MIN_SIZE: usize = 40;

/// The length a tree claims in its first eight bytes, if that is believable and the whole
/// tree lies in `ram`.
pub fn length(at: usize, header: [u8; 8], ram: &Range<usize>) -> Option<usize> {
    let total = u32::from_be_bytes([header[4], header[5], header[6], header[7]]) as usize;
    let end = at.checked_add(total)?;
    ((MIN_SIZE..=MAX_SIZE).contains(&total) && ram.contains(&at) && end <= ram.end).then_some(total)
}

/// Read the tree at address `at`.
///
/// # Safety
/// Every address in `ram` must be readable, and nothing may write the tree meanwhile.
pub unsafe fn read(at: usize, ram: &Range<usize>) -> Option<BootInfo> {
    if !at.is_multiple_of(4) || !ram.contains(&at) || ram.end - at < MIN_SIZE {
        return None;
    }
    // SAFETY: inside `ram`, which the caller says is readable.
    let header = unsafe { core::ptr::read(at as *const [u8; 8]) };
    let total = length(at, header, ram)?;
    // SAFETY: `length` checked that the whole tree is inside `ram`.
    fdt::parse(unsafe { core::slice::from_raw_parts(at as *const u8, total) }).ok()
}

/// Why the kernel cannot be loaded safely.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Conflict {
    TreeOnKernel,
    TreeOnLoader,
    ReservedOnKernel,
    ReservedOnLoader,
}

impl Conflict {
    pub fn describe(self) -> &'static str {
        match self {
            Conflict::TreeOnKernel => "device tree is where the kernel must go",
            Conflict::TreeOnLoader => "device tree is where the loader is",
            Conflict::ReservedOnKernel => "reserved memory is where the kernel must go",
            Conflict::ReservedOnLoader => "reserved memory is where the loader is",
        }
    }
}

fn overlap(a: &Range<u64>, b: &Range<u64>) -> bool {
    a.start < b.end && b.start < a.end
}

/// `tree` is the address of the device tree; `kernel` and `loader` are the memory each of
/// them needs.
pub fn conflict(
    info: &BootInfo,
    tree: u64,
    kernel: &Range<u64>,
    loader: &Range<u64>,
) -> Option<Conflict> {
    let tree = tree..tree.saturating_add(u64::from(info.total_size));
    if overlap(&tree, kernel) {
        return Some(Conflict::TreeOnKernel);
    }
    if overlap(&tree, loader) {
        return Some(Conflict::TreeOnLoader);
    }
    for &(at, size) in &info.reserved[..info.reserved_count] {
        let reserved = at..at.saturating_add(size);
        if size == 0 {
            continue;
        }
        if overlap(&reserved, kernel) {
            return Some(Conflict::ReservedOnKernel);
        }
        if overlap(&reserved, loader) {
            return Some(Conflict::ReservedOnLoader);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const TREE: &[u8] = include_bytes!("../../kernel/tests/virt-gicv2-1g-4cpu.dtb");
    const RAM: Range<usize> = 0x4000_0000..0x8000_0000;
    const KERNEL: Range<u64> = 0x4008_0000..0x40c8_0000;
    const LOADER: Range<u64> = 0x5000_0000..0x5003_0000;

    fn header(total: u32) -> [u8; 8] {
        let mut h = [0xd0, 0x0d, 0xfe, 0xed, 0, 0, 0, 0];
        h[4..].copy_from_slice(&total.to_be_bytes());
        h
    }

    #[test]
    fn lengths_outside_reason_or_ram_are_refused() {
        assert_eq!(length(0x4800_0000, header(4096), &RAM), Some(4096));
        assert_eq!(length(0x4800_0000, header(39), &RAM), None);
        assert_eq!(length(0x4800_0000, header(u32::MAX), &RAM), None);
        assert_eq!(length(0x3000_0000, header(4096), &RAM), None);
        assert_eq!(length(RAM.end - 100, header(4096), &RAM), None);
    }

    #[test]
    fn a_tree_in_memory_is_read() {
        #[repr(C, align(8))]
        struct Aligned([u8; TREE.len()]);
        let copy = Box::new(Aligned(TREE.try_into().unwrap()));
        let at = copy.0.as_ptr() as usize;
        // SAFETY: the range is exactly the buffer.
        let info = unsafe { read(at, &(at..at + TREE.len())) }.expect("parses");
        assert_eq!(info.cpus, 4);
        // SAFETY: as above; a misaligned address is refused before any read.
        assert!(unsafe { read(at + 1, &(at..at + TREE.len())) }.is_none());
    }

    #[test]
    fn conflicts_are_found() {
        let mut info = fdt::parse(TREE).unwrap();
        info.reserved_count = 0;
        let check = |info: &BootInfo, tree| conflict(info, tree, &KERNEL, &LOADER);
        assert_eq!(check(&info, 0x4800_0000), None);
        assert_eq!(check(&info, KERNEL.start), Some(Conflict::TreeOnKernel));
        assert_eq!(
            check(&info, KERNEL.start - 16),
            Some(Conflict::TreeOnKernel)
        );
        assert_eq!(check(&info, LOADER.end - 8), Some(Conflict::TreeOnLoader));
        info.reserved_count = 1;
        info.reserved[0] = (KERNEL.end - 1, 16);
        assert_eq!(check(&info, 0x4800_0000), Some(Conflict::ReservedOnKernel));
        info.reserved[0] = (LOADER.start, 16);
        assert_eq!(check(&info, 0x4800_0000), Some(Conflict::ReservedOnLoader));
        info.reserved[0] = (KERNEL.start, 0);
        assert_eq!(check(&info, 0x4800_0000), None);
        info.reserved[0] = (KERNEL.end, 16);
        assert_eq!(check(&info, 0x4800_0000), None);
    }
}
