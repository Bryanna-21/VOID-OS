//! Nebula Boot. Started by firmware, an earlier loader or QEMU as if it were a kernel; it
//! picks an A/B slot, verifies the kernel in it and hands over with the MMU still off,
//! passing the same device tree.
#![cfg_attr(target_os = "none", no_std, no_main)]

#[cfg(not(target_os = "none"))]
fn main() {
    eprintln!("nebula-boot is bare metal: build it with ./build.sh");
}

#[cfg(target_os = "none")]
#[path = "board/virt.rs"]
mod board;
#[cfg(target_os = "none")]
#[allow(dead_code)]
#[path = "../../kernel/src/bootfmt.rs"]
mod bootfmt;
#[path = "../../kernel/src/ed25519.rs"]
mod ed25519;
#[cfg(target_os = "none")]
#[allow(dead_code)]
#[path = "../../kernel/src/fdt.rs"]
mod fdt;
#[cfg(target_os = "none")]
#[path = "../../kernel/src/sha256.rs"]
mod sha256;
#[path = "../../kernel/src/sha512.rs"]
mod sha512;
#[cfg(target_os = "none")]
#[allow(dead_code)]
#[path = "../../kernel/src/drivers/virtio_blk.rs"]
mod virtio_blk;

#[cfg(target_os = "none")]
mod loader {
    use crate::bootfmt::{self, Control, LoadError};
    use crate::{board, fdt};
    use core::fmt::Write;

    #[cfg(target_arch = "aarch64")]
    core::arch::global_asm!(
        r#"
.section .text.boot, "ax"
.global _start
_start:
    b       1f
    .long   0
    .quad   0x80000
    .quad   __image_size
    .quad   0x2
    .quad   0, 0, 0
    .ascii  "ARM\x64"
    .long   0
1:  msr     daifset, #0xf
    mov     x19, x0                 // device tree
    adr     x1, _start              // where we are
    ldr     x2, =_start             // where we were linked
    cmp     x1, x2
    b.eq    3f
    ldr     x3, =__load_end
    mov     x4, x2
2:  ldr     x5, [x1], #8
    str     x5, [x4], #8
    cmp     x4, x3
    b.lo    2b
    dsb     sy
    ic      iallu
    dsb     sy
    isb
    ldr     x1, =3f
    br      x1
3:  ldr     x1, =__bss_start
    ldr     x2, =__bss_end
4:  cmp     x1, x2
    b.hs    5f
    str     xzr, [x1], #8
    b       4b
5:  ldr     x1, =__stack_top
    mov     sp, x1
    mov     x0, x19
    bl      loader_main
6:  wfe
    b       6b
.ltorg

.section .text.handoff, "ax"
.global handoff
handoff:                            // x0 = entry, x1 = device tree
    dsb     sy
    ic      iallu
    dsb     sy
    isb
    mov     x9, x0
    mov     x0, x1
    mov     x1, xzr
    mov     x2, xzr
    mov     x3, xzr
    br      x9
"#
    );

    #[cfg(target_arch = "arm")]
    core::arch::global_asm!(
        r#"
.syntax unified
.arm
.section .text.boot, "ax"
.global _start
_start:
    .rept 8
    mov     r0, r0
    .endr
    b       1f
    .word   0x016f2818
    .word   0
    .word   __image_size
    .word   0x04030201
1:  cpsid   aif
    mov     r8, r2                  // device tree
    adr     r1, _start
    ldr     r2, =_start
    cmp     r1, r2
    beq     3f
    ldr     r3, =__load_end
    mov     r4, r2
2:  ldr     r5, [r1], #4
    str     r5, [r4], #4
    cmp     r4, r3
    blo     2b
    dsb
    mov     r0, #0
    mcr     p15, 0, r0, c7, c5, 0
    dsb
    isb
    ldr     r1, =3f
    bx      r1
3:  ldr     r1, =__bss_start
    ldr     r2, =__bss_end
    mov     r0, #0
4:  cmp     r1, r2
    strlo   r0, [r1], #4
    blo     4b
    ldr     sp, =__stack_top
    mov     r0, r8
    bl      loader_main
5:  wfe
    b       5b
.ltorg

.section .text.handoff, "ax"
.global handoff
handoff:                            // r0 = entry, r1 = device tree
    dsb
    mov     r3, #0
    mcr     p15, 0, r3, c7, c5, 0
    dsb
    isb
    mov     r12, r0
    mov     r2, r1
    mov     r0, #0
    mvn     r1, #0
    bx      r12
"#,
        options(raw)
    );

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

    fn device_tree(ptr: usize) -> Option<fdt::BootInfo> {
        if !ptr.is_multiple_of(4) || !(0x4000_0000..0x8000_0000).contains(&ptr) {
            return None;
        }
        // SAFETY: aligned and inside the first GiB of RAM.
        let total = u32::from_be(unsafe { core::ptr::read((ptr + 4) as *const u32) }) as usize;
        if !(40..=2 << 20).contains(&total) {
            return None;
        }
        // SAFETY: bounded range of RAM that nothing writes during boot.
        fdt::parse(unsafe { core::slice::from_raw_parts(ptr as *const u8, total) }).ok()
    }

    #[unsafe(no_mangle)]
    extern "C" fn loader_main(dtb: usize) -> ! {
        let Some(info) = device_tree(dtb) else {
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

        // The kernel and its zeroed data must not land on the device tree or on us.
        let room = bootfmt::MAX_IMAGE + (4 << 20);
        let (lo, hi) = (board::KERNEL_LOAD, board::KERNEL_LOAD + room);
        if dtb < hi && dtb + info.total_size as usize > lo {
            fail("device tree is where the kernel must go");
        }
        let reserved = &info.reserved[..info.reserved_count];
        if reserved
            .iter()
            .any(|&(a, s)| a < hi as u64 && a.saturating_add(s) > lo as u64)
        {
            fail("reserved memory is where the kernel must go");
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
