//! AArch64 stage-1 descriptor encoding (4 KiB granule). Pure; no hardware access.

pub const VALID: u64 = 1;
pub const TABLE: u64 = 0b11;
pub const PAGE_DESC: u64 = 0b11;
pub const BLOCK: u64 = 0b01;
pub const AF: u64 = 1 << 10;
pub const SH_INNER: u64 = 0b11 << 8;
pub const AP_EL0: u64 = 1 << 6; // AP[1]=1: accessible from EL0
pub const AP_RO: u64 = 1 << 7; // AP[2]=1: read-only at EL1
pub const PXN: u64 = 1 << 53;
pub const UXN: u64 = 1 << 54;
pub const ATTR_DEVICE: u64 = 0 << 2; // MAIR index 0
pub const ATTR_NORMAL: u64 = 1 << 2; // MAIR index 1
pub const ADDR_MASK: u64 = 0x0000_ffff_ffff_f000;

pub const MAIR: u64 = 0x04 | (0xff << 8); // idx0 Device-nGnRE, idx1 Normal WB

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Text,
    Rodata,
    Data,
    Device,
    UserText,
    UserData,
    UserRodata,
}

pub fn attrs(kind: Kind) -> u64 {
    match kind {
        Kind::Text => AF | SH_INNER | ATTR_NORMAL | AP_RO | UXN,
        Kind::Rodata => AF | SH_INNER | ATTR_NORMAL | AP_RO | PXN | UXN,
        Kind::Data => AF | SH_INNER | ATTR_NORMAL | PXN | UXN,
        // Device memory is outer-shareable by definition; SH bits ignored but set to 0b10.
        Kind::Device => AF | (0b10 << 8) | ATTR_DEVICE | PXN | UXN,
        Kind::UserText => AF | SH_INNER | ATTR_NORMAL | AP_EL0 | AP_RO | PXN,
        Kind::UserData => AF | SH_INNER | ATTR_NORMAL | AP_EL0 | PXN | UXN,
        Kind::UserRodata => AF | SH_INNER | ATTR_NORMAL | AP_EL0 | AP_RO | PXN | UXN,
    }
}

pub fn table_desc(next: u64) -> u64 {
    (next & ADDR_MASK) | TABLE
}
pub fn block_desc(pa: u64, kind: Kind) -> u64 {
    (pa & ADDR_MASK) | BLOCK | attrs(kind)
}
pub fn page_desc(pa: u64, kind: Kind) -> u64 {
    (pa & ADDR_MASK) | PAGE_DESC | attrs(kind)
}

/// TCR_EL1 for a 39-bit TTBR0 space, 4 KiB granule, WB-WA inner/outer cacheable,
/// inner-shareable, TTBR1 walks disabled. `ips` is ID_AA64MMFR0_EL1.PARange (0..=6).
pub fn tcr(ips: u64) -> u64 {
    let t0sz = 64 - 39;
    t0sz | (0b01 << 8) | (0b01 << 10) | (0b11 << 12) | (1 << 23) | ((ips & 7) << 32)
}

/// Writable and executable at once is never produced by `attrs`.
pub fn is_wx(desc: u64) -> bool {
    desc & AP_RO == 0 && (desc & PXN == 0 || desc & UXN == 0)
}
