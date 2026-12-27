//! The bare-metal start of Nebula Boot: `entry.S` runs first and calls `loader_main`.
//! Everything else is in `lib.rs`.
#![cfg_attr(target_os = "none", no_std, no_main)]

#[cfg(not(target_os = "none"))]
fn main() {
    eprintln!("nebula-boot is bare metal: build it with ./build.sh");
}

#[cfg(all(target_os = "none", target_arch = "aarch64"))]
core::arch::global_asm!(".equ NEBULA_A64, 1", include_str!("entry.S"), options(raw));
#[cfg(all(target_os = "none", target_arch = "arm"))]
core::arch::global_asm!(".equ NEBULA_A64, 0", include_str!("entry.S"), options(raw));

#[cfg(target_os = "none")]
#[unsafe(no_mangle)]
extern "C" fn loader_main(dtb: usize) -> ! {
    unsafe extern "C" {
        static __start: u8;
        static __stack_top: u8;
    }
    // Only the addresses of the linker's symbols are used.
    let own = (&raw const __start) as u64..(&raw const __stack_top) as u64;
    nebula_boot::run(dtb, own)
}
