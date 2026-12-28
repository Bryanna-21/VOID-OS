//! Process 1. The kernel gives it the whole filesystem and, if there is one, the screen.
//! It checks that the root filesystem holds the system programs, starts the recovery
//! shell and the launcher, and starts them again if they stop.
#![cfg_attr(target_os = "none", no_std, no_main)]
use libos::*;

const FS: usize = BOOT_HANDLE;
const DISPLAY: usize = DISPLAY_HANDLE;
const ALL: u32 = RIGHT_READ | RIGHT_WRITE | RIGHT_GRANT;
/// Restarts before giving up on a program that keeps stopping.
const RESTARTS: usize = 5;

fn present(name: &str) -> bool {
    let h = open(FS, name, 0);
    if h < 0 {
        println!("init: {name} is missing: {}", io::describe(h));
        return false;
    }
    close(h as usize);
    true
}

/// The shell gets the filesystem as its handle 0.
fn start_shell() -> isize {
    spawn(FS, "sys/shell", FS, ALL, 0)
}

fn start_launcher() -> isize {
    // The launcher alone may watch for the close gesture; it does not pass that on.
    let screen = ALL | RIGHT_CONTROL;
    launch(FS, "sys/launcher", &[(FS, ALL), (DISPLAY, screen)])
}

/// Keep `name` running until it has stopped too often.
fn supervise(name: &str, mut pid: isize, start: fn() -> isize) {
    for _ in 0..RESTARTS {
        if pid < 0 {
            println!("init: cannot start {name}: {}", io::describe(pid));
        } else {
            let status = wait(pid as usize);
            println!("init: {name} stopped with {status}, starting it again");
        }
        sleep(100);
        pid = start();
    }
    println!("init: giving up on {name}");
}

fn main(_: usize) -> usize {
    println!(
        "init: pid {}, {} cpu(s), {} MiB RAM",
        info(INFO_PID),
        info(INFO_NCPU),
        info(INFO_RAM_MIB)
    );
    // Started by hand from the shell, there is no filesystem to work with.
    let mut name = [0u8; NAME_MAX];
    if list(FS, 0, &mut name) < 0 {
        println!("init: no root filesystem");
        return 2;
    }
    let screen = screen_size(DISPLAY).is_some();
    let shell = present("sys/shell");
    if screen && present("sys/launcher") {
        let spare = if shell { start_shell() } else { E_NOENT };
        supervise("launcher", start_launcher(), start_launcher);
        if spare >= 0 {
            supervise("shell", spare, start_shell);
        }
    } else if shell {
        supervise("shell", start_shell(), start_shell);
    }
    // Stay alive: ending would leave the machine with nothing in charge.
    loop {
        sleep(1000);
    }
}

entry!(main);

#[cfg(not(target_os = "none"))]
fn main() {}
