//! Runtime for Nebula Mobile user programs: system calls, console and file helpers, and
//! the screen toolkit.
#![cfg_attr(not(test), no_std)]

#[path = "../../../kernel/src/syscall/abi.rs"]
pub mod abi;
#[path = "../../../kernel/src/gfx.rs"]
pub mod gfx;
#[path = "../../../kernel/src/touch.rs"]
pub mod touch;

pub mod calc;
#[path = "../../../kernel/src/calendar.rs"]
pub mod calendar;
pub mod contacts;
pub mod edit;
pub mod html;
pub mod http;
pub mod io;
pub mod log;
pub mod modem;
pub mod net;
#[path = "../../../kernel/src/package.rs"]
pub mod package;
pub mod packages;
pub mod pinpad;
pub mod settings;
pub mod syscall;
pub mod ui;

pub use abi::*;
pub use io::print;
pub use syscall::*;

#[macro_export]
macro_rules! println {
    ($($a:tt)*) => { $crate::print(core::format_args!($($a)*)) };
}

/// Defines the program entry point.
#[macro_export]
macro_rules! entry {
    ($main:path) => {
        #[unsafe(no_mangle)]
        #[unsafe(link_section = ".text._start")]
        pub extern "C" fn _start(arg: usize) -> ! {
            $crate::exit($main(arg))
        }
    };
}

#[cfg(target_os = "none")]
#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    write(b"user program panicked\n");
    exit(101)
}
