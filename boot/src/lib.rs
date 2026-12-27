//! Nebula Boot. Started by firmware, an earlier loader or QEMU as if it were a kernel; it
//! picks an A/B slot, verifies the kernel in it and hands over with the MMU still off,
//! passing the same device tree. `main.rs` and `entry.S` are the bare-metal start; this is
//! the rest.
#![cfg_attr(not(test), no_std)]

pub mod dtb;

#[cfg(target_os = "none")]
#[path = "board/virt.rs"]
mod board;
#[cfg(target_os = "none")]
#[allow(dead_code)]
#[path = "../../kernel/src/bootfmt.rs"]
mod bootfmt;
#[allow(dead_code)]
#[path = "../../kernel/src/ed25519.rs"]
mod ed25519;
#[allow(dead_code)]
#[path = "../../kernel/src/fdt.rs"]
pub mod fdt;
#[cfg(target_os = "none")]
#[path = "../../kernel/src/sha256.rs"]
mod sha256;
#[allow(dead_code)]
#[path = "../../kernel/src/sha512.rs"]
mod sha512;
#[cfg(target_os = "none")]
#[allow(dead_code)]
#[path = "../../kernel/src/drivers/virtio_blk.rs"]
mod virtio_blk;

#[cfg(target_os = "none")]
pub use loader::run;

#[cfg(target_os = "none")]
mod loader {
    use crate::bootfmt::{self, Control, LoadError};
    use crate::{board, dtb, fdt};
    use core::fmt::Write;
    use core::ops::Range;

    unsafe extern "C" {
        fn handoff(entry: usize, dtb: usize) -> !;
    }

    #[cfg(target_arch = "aarch64")]
    const ARCH: u32 = bootfmt::ARCH_AARCH64;
    #[cfg(target_arch = "arm")]
    const ARCH: u32 = bootfmt::ARCH_ARMV7;

    struct Console;
    impl Write for Console {
        fn write_str(&mut self, s: &str) -> core::fmt::Result {
            for b in s.bytes() {
                if b == b'\n' {
                    board::put(b'\r');
                }
                board::put(b);
            }
            Ok(())
        }
    }
    macro_rules! say {
        ($($a:tt)*) => { let _ = writeln!(Console, $($a)*); };
    }

    /// The key images must be signed with, fixed when the loader is built.
    const KEY: Option<[u8; 32]> = match option_env!("NEBULA_BOOT_PUBKEY") {
        Some(hex) if !hex.is_empty() => Some(parse_key(hex.as_bytes())),
        _ => None,
    };

    /// A malformed key stops the build: it must never silently mean "no key".
    const fn parse_key(hex: &[u8]) -> [u8; 32] {
        const fn nibble(c: u8) -> u8 {
            match c {
                b'0'..=b'9' => c - b'0',
                b'a'..=b'f' => c - b'a' + 10,
                _ => panic!("NEBULA_BOOT_PUBKEY must be lower-case hex"),
            }
        }
        assert!(hex.len() == 64, "NEBULA_BOOT_PUBKEY must be 64 hex digits");
        let mut key = [0; 32];
        let mut i = 0;
        while i < 32 {
            key[i] = nibble(hex[2 * i]) << 4 | nibble(hex[2 * i + 1]);
            i += 1;
        }
        key
    }

    /// Pick a slot, check it and start it. `own` is the memory the loader itself occupies.
    pub fn run(dtb: usize, own: Range<u64>) -> ! {
        // SAFETY: RAM is mapped one to one with the MMU off, and nothing writes the tree.
        let Some(info) = (unsafe { dtb::read(dtb, &board::RAM) }) else {
            say!("Nebula Boot: no usable device tree");
            board::poweroff(fdt::PsciConduit::Absent);
        };
        board::set_uart(&info);
        say!("Nebula Boot {}", env!("CARGO_PKG_VERSION"));
        if KEY.is_none() {
            say!("boot: built without a key, signatures are NOT checked");
        }
        let fail = |why: &str| -> ! {
            say!("boot: {why}");
            board::poweroff(info.psci)
        };

        // The kernel and its zeroed data must not land on the device tree, on reserved
        // memory or on us.
        let room = (bootfmt::MAX_IMAGE + (4 << 20)) as u64;
        let kernel = board::KERNEL_LOAD as u64..board::KERNEL_LOAD as u64 + room;
        if let Some(conflict) = dtb::conflict(&info, dtb as u64, &kernel, &own) {
            fail(conflict.describe());
        }
        let Some(mut disk) = board::find_disk(&info) else {
            fail("no boot disk");
        };
        let Some(mut control) = Control::load(&mut disk) else {
            fail("boot control block is damaged");
        };
        // SAFETY: RAM reserved for the kernel; the checks above keep it clear.
        let target = unsafe {
            core::slice::from_raw_parts_mut(board::KERNEL_LOAD as *mut u8, bootfmt::MAX_IMAGE)
        };
        while let Some(slot) = control.choose() {
            let name = bootfmt::slot_name(slot);
            // Recorded before trying, so that a hang still uses up an attempt.
            if !control.store(&mut disk) {
                fail("cannot write the boot disk");
            }
            match bootfmt::load_slot(&mut disk, slot, ARCH, KEY.as_ref(), target) {
                Ok(n) => {
                    let how = if KEY.is_some() { "signature" } else { "sha256" };
                    say!("boot: slot {name}, {n} bytes, {how} ok");
                    // SAFETY: a verified kernel image is at its load address.
                    unsafe { handoff(board::KERNEL_LOAD, dtb) }
                }
                Err(e) => {
                    let why = match e {
                        LoadError::Damaged => "is damaged",
                        LoadError::BadSignature => "is not signed with our key",
                    };
                    say!("boot: slot {name} {why}, disabling it");
                    control.disable(slot);
                    control.store(&mut disk);
                }
            }
        }
        fail("no bootable slot")
    }

    #[panic_handler]
    fn panic(info: &core::panic::PanicInfo<'_>) -> ! {
        say!("boot panic: {info}");
        board::poweroff(fdt::PsciConduit::Absent)
    }
}
