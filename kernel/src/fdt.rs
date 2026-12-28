//! Bounded flattened-device-tree reader. Every access is range-checked; malformed
//! input yields an error, never a panic or an out-of-range read.

pub const MAX_CPUS: usize = 8;
pub const MAX_VIRTIO: usize = 32;
pub const MAX_RESERVED: usize = 32;

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum FdtError {
    TooSmall,
    BadMagic,
    BadHeader,
    Truncated,
    BadToken,
    NoMemory,
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum PsciConduit {
    Hvc,
    Smc,
    Absent,
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum GicKind {
    None,
    V2 { dist: u64, cpu: u64 },
    V3 { dist: u64, redist: u64 },
}

/// A PCI Express host bridge with memory-mapped configuration space.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pcie {
    pub ecam: u64,
    pub ecam_size: u64,
    /// The window below 4 GiB for device memory: address (same on the bus) and size.
    pub window: u64,
    pub window_size: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BootInfo {
    pub mem_base: u64,
    pub mem_size: u64,
    /// CPUs listed in the tree (may exceed MAX_CPUS).
    pub cpus: u32,
    /// Hardware ids (`reg`) of the first MAX_CPUS CPUs.
    pub cpu_ids: [u64; MAX_CPUS],
    pub psci: PsciConduit,
    pub gic: GicKind,
    pub uart: Option<u64>,
    /// An Arm PL031 real-time clock.
    pub rtc: Option<u64>,
    pub pcie: Option<Pcie>,
    pub virtio: [u64; MAX_VIRTIO],
    pub virtio_count: usize,
    /// (address, size) ranges the kernel must not use.
    pub reserved: [(u64, u64); MAX_RESERVED],
    pub reserved_count: usize,
    pub bootargs: [u8; 64],
    pub bootargs_len: usize,
    pub total_size: u32,
}

const MAGIC: u32 = 0xd00d_feed;
const BEGIN_NODE: u32 = 1;
const END_NODE: u32 = 2;
const PROP: u32 = 3;
const NOP: u32 = 4;
const END: u32 = 9;

fn be32(b: &[u8], off: usize) -> Option<u32> {
    let end = off.checked_add(4)?;
    let s = b.get(off..end)?;
    Some(u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
}

fn cells(b: &[u8], off: usize, n: u32) -> Option<(u64, usize)> {
    if n == 0 || n > 2 {
        return None;
    }
    let mut v = 0u64;
    for i in 0..n as usize {
        v = (v << 32) | be32(b, off + i * 4)? as u64;
    }
    Some((v, off + n as usize * 4))
}

fn cstr(b: &[u8], off: usize) -> Option<&[u8]> {
    let tail = b.get(off..)?;
    let n = tail.iter().position(|&c| c == 0)?;
    Some(&tail[..n])
}

fn has_compat(data: &[u8], want: &[u8]) -> bool {
    data.split(|&c| c == 0).any(|s| s == want)
}

/// What we remember about the node currently open at depth 2 (or 3).
#[derive(Clone, Copy, Default)]
struct Node {
    memory: bool,
    psci: bool,
    cpus: bool,
    chosen: bool,
    reserved: bool,
    intc: bool,
    gic2: bool,
    gic3: bool,
    uart: bool,
    rtc: bool,
    virtio: bool,
    pcie: bool,
    /// Size given with the first `reg` address.
    size: u64,
    window: (u64, u64),
    reg: [u64; 2],
    regs: u32,
}

/// Parse `blob` (the bytes at the DTB pointer, at least `totalsize` long).
pub fn parse(blob: &[u8]) -> Result<BootInfo, FdtError> {
    if blob.len() < 40 {
        return Err(FdtError::TooSmall);
    }
    if be32(blob, 0) != Some(MAGIC) {
        return Err(FdtError::BadMagic);
    }
    let total = be32(blob, 4).ok_or(FdtError::TooSmall)? as usize;
    if total < 40 || total > blob.len() {
        return Err(FdtError::BadHeader);
    }
    let word = |o| be32(blob, o).map(|v| v as usize).ok_or(FdtError::BadHeader);
    let (off_struct, off_strings, off_rsv) = (word(8)?, word(12)?, word(16)?);
    let (sz_strings, sz_struct) = (word(32)?, word(36)?);
    let st_end = off_struct
        .checked_add(sz_struct)
        .ok_or(FdtError::BadHeader)?;
    let sr_end = off_strings
        .checked_add(sz_strings)
        .ok_or(FdtError::BadHeader)?;
    if st_end > total || sr_end > total || !off_struct.is_multiple_of(4) {
        return Err(FdtError::BadHeader);
    }
    let st = &blob[off_struct..st_end];
    let strs = &blob[off_strings..sr_end];

    let mut info = BootInfo {
        mem_base: 0,
        mem_size: 0,
        cpus: 0,
        cpu_ids: [0; MAX_CPUS],
        psci: PsciConduit::Absent,
        gic: GicKind::None,
        uart: None,
        rtc: None,
        pcie: None,
        virtio: [0; MAX_VIRTIO],
        virtio_count: 0,
        reserved: [(0, 0); MAX_RESERVED],
        reserved_count: 0,
        bootargs: [0; 64],
        bootargs_len: 0,
        total_size: total as u32,
    };
    let reserve = |info: &mut BootInfo, a: u64, s: u64| {
        if s != 0 && info.reserved_count < MAX_RESERVED {
            info.reserved[info.reserved_count] = (a, s);
            info.reserved_count += 1;
            true
        } else {
            s == 0
        }
    };
    // The header's memory reservation block: (u64, u64) pairs ending with zeros.
    let mut o = off_rsv;
    loop {
        let t = &blob[..total];
        let (a, n) = cells(t, o, 2).ok_or(FdtError::Truncated)?;
        let (s, n) = cells(t, n, 2).ok_or(FdtError::Truncated)?;
        if a == 0 && s == 0 {
            break;
        }
        if !reserve(&mut info, a, s) {
            return Err(FdtError::BadHeader);
        }
        o = n;
    }

    let (mut addr_cells, mut size_cells) = (2u32, 1u32);
    let mut depth = 0usize;
    let mut node = Node::default();
    let mut mem = false;
    let mut pos = 0usize;
    loop {
        let tok = be32(st, pos).ok_or(FdtError::Truncated)?;
        pos += 4;
        match tok {
            BEGIN_NODE => {
                let name = cstr(st, pos).ok_or(FdtError::Truncated)?;
                pos = (pos + name.len() + 1 + 3) & !3;
                depth += 1;
                if depth == 2 {
                    node = Node {
                        memory: name.starts_with(b"memory"),
                        psci: name == b"psci",
                        cpus: name == b"cpus",
                        chosen: name == b"chosen",
                        reserved: name == b"reserved-memory",
                        intc: name.starts_with(b"intc") || name.starts_with(b"interrupt"),
                        ..Node::default()
                    };
                } else if depth == 3 && node.cpus && name.starts_with(b"cpu@") {
                    info.cpus = info.cpus.saturating_add(1);
                }
            }
            END_NODE => {
                if depth == 0 {
                    return Err(FdtError::BadToken);
                }
                if depth == 2 {
                    if node.intc && node.regs == 2 {
                        if node.gic3 {
                            info.gic = GicKind::V3 {
                                dist: node.reg[0],
                                redist: node.reg[1],
                            };
                        } else if node.gic2 {
                            info.gic = GicKind::V2 {
                                dist: node.reg[0],
                                cpu: node.reg[1],
                            };
                        }
                    }
                    if node.pcie && node.regs > 0 && node.window.1 != 0 {
                        info.pcie = Some(Pcie {
                            ecam: node.reg[0],
                            ecam_size: node.size,
                            window: node.window.0,
                            window_size: node.window.1,
                        });
                    }
                    if node.regs > 0 {
                        if node.uart && info.uart.is_none() {
                            info.uart = Some(node.reg[0]);
                        }
                        if node.rtc && info.rtc.is_none() {
                            info.rtc = Some(node.reg[0]);
                        }
                        if node.virtio && info.virtio_count < MAX_VIRTIO {
                            info.virtio[info.virtio_count] = node.reg[0];
                            info.virtio_count += 1;
                        }
                    }
                    node = Node::default();
                }
                depth -= 1;
            }
            PROP => {
                let len = be32(st, pos).ok_or(FdtError::Truncated)? as usize;
                let nameoff = be32(st, pos + 4).ok_or(FdtError::Truncated)? as usize;
                pos += 8;
                let dend = pos.checked_add(len).ok_or(FdtError::Truncated)?;
                let data = st.get(pos..dend).ok_or(FdtError::Truncated)?;
                pos = (dend + 3) & !3;
                let pname = cstr(strs, nameoff).ok_or(FdtError::BadHeader)?;
                let pair = |o: usize| -> Option<(u64, u64, usize)> {
                    let (a, n) = cells(data, o, addr_cells)?;
                    let (s, n) = cells(data, n, size_cells)?;
                    Some((a, s, n))
                };
                if depth == 1 {
                    if pname == b"#address-cells" {
                        addr_cells = be32(data, 0).ok_or(FdtError::Truncated)?;
                    } else if pname == b"#size-cells" {
                        size_cells = be32(data, 0).ok_or(FdtError::Truncated)?;
                    }
                } else if depth == 2 {
                    if pname == b"compatible" {
                        node.uart = has_compat(data, b"arm,pl011");
                        node.rtc = has_compat(data, b"arm,pl031");
                        node.virtio = has_compat(data, b"virtio,mmio");
                        node.pcie = has_compat(data, b"pci-host-ecam-generic");
                        node.gic3 = has_compat(data, b"arm,gic-v3");
                        node.gic2 = has_compat(data, b"arm,cortex-a15-gic")
                            || has_compat(data, b"arm,gic-400");
                    } else if pname == b"method" && node.psci {
                        info.psci = match cstr(data, 0) {
                            Some(b"hvc") => PsciConduit::Hvc,
                            Some(b"smc") => PsciConduit::Smc,
                            _ => PsciConduit::Absent,
                        };
                    } else if pname == b"bootargs" && node.chosen {
                        let s = cstr(data, 0).unwrap_or(&[]);
                        let n = s.len().min(info.bootargs.len());
                        info.bootargs[..n].copy_from_slice(&s[..n]);
                        info.bootargs_len = n;
                    } else if pname == b"ranges" {
                        // PCI entries: 3 cells of bus address, then the processor's
                        // address and the size. Keep 32-bit memory space mapped 1:1.
                        // (The node's `compatible` may come later, so this is kept for
                        // any node whose entries have this shape.)
                        let parent = addr_cells as usize * 4;
                        let entry = 12 + parent + 8;
                        for e in data.chunks_exact(entry) {
                            let space = be32(e, 0).map(|v| v >> 24 & 3);
                            let bus = cells(e, 4, 2).map(|v| v.0);
                            let cpu = cells(e, 12, addr_cells).map(|v| v.0);
                            let size = cells(e, 12 + parent, 2).map(|v| v.0);
                            if let (Some(2), Some(bus), Some(cpu), Some(size)) =
                                (space, bus, cpu, size)
                                && bus == cpu
                            {
                                node.window = (cpu, size);
                            }
                        }
                    } else if pname == b"reg" {
                        if node.memory {
                            if !mem {
                                let (a, s, _) = pair(0).ok_or(FdtError::BadHeader)?;
                                (info.mem_base, info.mem_size, mem) = (a, s, true);
                            }
                        } else if let Some((a, size, n)) = pair(0) {
                            node.size = size;
                            node.reg[0] = a;
                            node.regs = 1;
                            if let Some((b, _, _)) = pair(n) {
                                node.reg[1] = b;
                                node.regs = 2;
                            }
                        }
                    }
                } else if depth == 3 {
                    if pname == b"reg" && node.cpus {
                        // /cpus uses its own #address-cells; the id is the last word.
                        let i = (info.cpus as usize).saturating_sub(1);
                        if i < MAX_CPUS && len >= 4 {
                            info.cpu_ids[i] =
                                be32(data, len - 4).ok_or(FdtError::Truncated)? as u64;
                        }
                    } else if pname == b"reg" && node.reserved {
                        let (a, s, _) = pair(0).ok_or(FdtError::BadHeader)?;
                        if !reserve(&mut info, a, s) {
                            return Err(FdtError::BadHeader);
                        }
                    }
                }
            }
            NOP => {}
            END => break,
            _ => return Err(FdtError::BadToken),
        }
    }
    if !mem || info.mem_size == 0 {
        return Err(FdtError::NoMemory);
    }
    Ok(info)
}
