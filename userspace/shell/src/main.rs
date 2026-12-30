//! A minimal recovery and diagnostic shell on the serial console.
#![cfg_attr(target_os = "none", no_std, no_main)]
use libos::io::{self, LineEditor, describe, word};
use libos::package;
use libos::packages;
use libos::*;

const FS: usize = BOOT_HANDLE;
const ALL: u32 = RIGHT_READ | RIGHT_WRITE | RIGHT_GRANT;

const HELP: [&str; 17] = [
    "help              this list",
    "ls                list files",
    "cat NAME          show a file",
    "write NAME TEXT   replace a file with TEXT",
    "rm NAME           remove a file",
    "cp NAME NEW       copy a file",
    "mv NAME NEW       rename or move a file",
    "mkdir NAME        make a folder (on FAT32 and ext2 disks)",
    "run NAME          run a program that needs no permissions",
    "info | mem | uptime   about this machine",
    "ps                list running programs",
    "pkg [install FILE | remove NAME]   list, install or remove apps",
    "reboot            restart the machine",
    "poweroff          turn the machine off",
    "exit              end this shell; a new one starts",
    "test              run the user-space self-test",
    "(backspace edits the line)",
];

fn report(what: &str, result: Result<(), isize>) {
    if let Err(e) = result {
        println!("{what}: {}", describe(e));
    }
}

/// Start a program, wait for it and say how it ended.
fn run(name: &str, give: usize, mask: u32) {
    let pid = spawn(FS, name, give, mask, 0);
    if pid < 0 {
        println!("{name}: {}", describe(pid));
        return;
    }
    let status = wait(pid as usize);
    if status >= 0 && status as usize & STATUS_FAULT != 0 {
        println!("{name}: stopped by a fault");
    } else {
        println!("{name}: ended with {status}");
    }
}

fn ps() {
    println!("PID        PARENT     KiB   CPU s  STATE    NAME");
    for i in 0.. {
        match process(FS, i) {
            Ok(p) => println!(
                "{:<10} {:<10} {:<5} {:<6} {:<8} {}",
                p.pid,
                p.parent,
                p.pages * 4,
                p.ticks / 100,
                p.state_name(),
                p.name()
            ),
            Err(E_NOENT) => break,
            Err(e) => {
                println!("ps: {}", describe(e));
                break;
            }
        }
    }
}

/// The installed apps, or `install FILE` and `remove NAME`.
fn pkg(action: &str, target: &str) {
    let (done, result) = match action {
        "" => {
            packages::each_file(FS, |path| {
                if !path.starts_with(package::DIR) || path.ends_with(".new") {
                    return;
                }
                if let Some(m) = packages::manifest(FS, path) {
                    println!("{:<16} version {}", m.name(), m.version);
                }
            });
            return;
        }
        "install" if !target.is_empty() => ("installed", install(FS, target)),
        "remove" if !target.is_empty() => ("removed", uninstall(FS, target)),
        _ => {
            println!("usage: pkg | pkg install FILE | pkg remove NAME");
            return;
        }
    };
    if result == 0 {
        println!("{done}");
    } else {
        println!("pkg {action}: {}", describe(result));
    }
}

fn command(line: &str) {
    let (verb, rest) = word(line);
    let (name, text) = word(rest);
    match (verb, name) {
        ("", _) => {}
        ("help", _) => {
            for h in HELP {
                println!("{h}");
            }
        }
        ("ls", _) => report(
            "ls",
            io::for_each_file(FS, |name| {
                if let Ok(name) = core::str::from_utf8(name) {
                    println!("{name}");
                }
            }),
        ),
        ("cat" | "write" | "rm" | "cp" | "mv" | "mkdir" | "run", "") => {
            println!("{verb}: which file?")
        }
        ("cat", _) => {
            let mut last = b'\n';
            let result = io::read_file(FS, name, |piece| {
                last = piece[piece.len() - 1];
                write(piece);
            });
            if last != b'\n' {
                write(b"\n");
            }
            report(name, result);
        }
        // The system programs are reinstalled at boot; keep them from being broken.
        ("write" | "rm" | "mv" | "mkdir", _) if name.starts_with("sys/") => {
            println!("{name}: system files are protected")
        }
        ("cp" | "mv", _) if text.is_empty() => println!("{verb}: to what name?"),
        ("cp" | "mv", _) if text.starts_with("sys/") => {
            println!("{text}: system files are protected")
        }
        ("cp", _) => report(text, io::copy_file(FS, name, text)),
        ("mv", _) => report(name, io::move_file(FS, name, text)),
        ("mkdir", _) => {
            let r = mkdir(FS, name);
            report(name, if r < 0 { Err(r) } else { Ok(()) });
        }
        ("write", _) => report(name, io::write_file(FS, name, text.as_bytes())),
        ("rm", _) => {
            let r = remove(FS, name);
            report(name, if r < 0 { Err(r) } else { Ok(()) });
        }
        ("run", _) => run(name, NO_HANDLE, 0),
        ("info", _) => println!(
            "pid {}, {} cpu(s), {} MiB RAM, running on cpu {}",
            info(INFO_PID),
            info(INFO_NCPU),
            info(INFO_RAM_MIB),
            info(INFO_CPU)
        ),
        ("mem", _) => println!(
            "{} KiB free of {} MiB",
            info(INFO_FREE_PAGES) * 4,
            info(INFO_RAM_MIB)
        ),
        ("uptime", _) => {
            let s = ticks() / 100;
            println!("up {:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60);
        }
        ("test", _) => run("sys/selftest", FS, ALL),
        ("ps", _) => ps(),
        ("pkg", _) => pkg(name, text),
        ("exit", _) => exit(0),
        ("reboot", _) => report("reboot", Err(power(FS, POWER_RESTART))),
        ("poweroff", _) => report("poweroff", Err(power(FS, POWER_OFF))),
        _ => println!("{verb}: unknown command, try help"),
    }
}

fn main(_: usize) -> usize {
    // Without the filesystem (`run sys/shell`) there is nothing to do, and reading the
    // console would take it away from the shell that started this one.
    let mut name = [0u8; NAME_MAX];
    if list(FS, 0, &mut name) < 0 {
        println!("shell: no filesystem");
        return 2;
    }
    println!("shell: recovery shell ready, type help");
    let mut line = LineEditor::new();
    loop {
        write(b"> ");
        command(line.read_line());
    }
}

entry!(main);

#[cfg(not(target_os = "none"))]
fn main() {}
