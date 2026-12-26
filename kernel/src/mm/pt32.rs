//! ARMv7-A short-descriptor encoding (SCTLR.TRE=0, AFE=0). Pure; no hardware access.
use crate::pt::Kind;

const B: u32 = 1 << 2;
const C: u32 = 1 << 3;

/// (ap[2:0], execute-never, device)
pub fn policy(kind: Kind) -> (u32, bool, bool) {
    match kind {
        Kind::Text => (0b101, false, false),
        Kind::Rodata => (0b101, true, false),
        Kind::Data => (0b001, true, false),
        Kind::Device => (0b001, true, true),
        Kind::UserText => (0b111, false, false),
        Kind::UserData => (0b011, true, false),
        Kind::UserRodata => (0b111, true, false),
    }
}

/// 4 KiB small-page descriptor (second level).
pub fn small_page(pa: u32, kind: Kind) -> u32 {
    let (ap, xn, dev) = policy(kind);
    let mem = if dev { B } else { (1 << 6) | C | B | (1 << 10) };
    (pa & 0xffff_f000) | 0b10 | xn as u32 | mem | ((ap & 3) << 4) | ((ap >> 2) << 9)
}

/// 1 MiB section descriptor (first level), domain 0. Non-executable sections also set PXN.
pub fn section(pa: u32, kind: Kind) -> u32 {
    let (ap, xn, dev) = policy(kind);
    let mem = if dev {
        B
    } else {
        (1 << 12) | C | B | (1 << 16)
    };
    let nx = if xn { (1 << 4) | 1 } else { 0 };
    (pa & 0xfff0_0000) | 0b10 | nx | mem | ((ap & 3) << 10) | ((ap >> 2) << 15)
}

pub fn table(l2: u32) -> u32 {
    (l2 & 0xffff_fc00) | 0b01
}
