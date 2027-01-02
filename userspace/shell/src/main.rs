//! A minimal recovery and diagnostic shell on the serial console.
#![cfg_attr(target_os = "none", no_std, no_main)]
use core::sync::atomic::{AtomicUsize, Ordering};
use libos::io::{self, LineEditor, describe, word};
use libos::package;
use libos::packages;
use libos::{http, net, *};

const FS: usize = BOOT_HANDLE;
const ALL: u32 = RIGHT_READ | RIGHT_WRITE | RIGHT_GRANT;

const HELP: [&str; 23] = [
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
    "update            install update.void into the spare boot slot",
    "erase everything  remove all files and apps, then restart",
    "poweroff          turn the machine off",
    "pin [reset]       is the screen locked by a PIN; forget a lost one",
    "net               the network address of this machine",
    "ping HOST         ask a machine to answer",
    "fetch URL [FILE]  get a web page (http only), show it or save it",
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

/// The address this machine has, and where it sends what is not local.
fn network() {
    match net::up(FS) {
        Ok(s) => {
            let m = s.mac;
            println!(
                "address {} mask {}",
                net::ip_text(s.ip).as_str(),
                net::ip_text(s.mask).as_str()
            );
            println!(
                "gateway {} dns {}",
                net::ip_text(s.gateway).as_str(),
                net::ip_text(s.dns).as_str()
            );
            println!(
                "mac {:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}",
                m[0], m[1], m[2], m[3], m[4], m[5]
            );
        }
        Err(e) => println!("net: {}", net::describe(e)),
    }
}

fn ping(host: &str) {
    let reply = net::resolve(FS, host).and_then(|ip| net::ping(FS, ip).map(|t| (ip, t)));
    match reply {
        Ok((ip, t)) => println!(
            "{host}: {} answered in {} ms",
            net::ip_text(ip).as_str(),
            t * 10
        ),
        Err(e) => println!("ping {host}: {}", net::describe(e)),
    }
}

/// The largest reply `fetch` takes.
const FETCH_MAX: usize = 256 * 1024;

/// Room for a reply, mapped once: nothing gives memory back before the shell ends.
fn fetch_buffer() -> Option<&'static mut [u8]> {
    static BUFFER: AtomicUsize = AtomicUsize::new(0);
    let mut at = BUFFER.load(Ordering::Relaxed);
    if at == 0 {
        at = map(FETCH_MAX.div_ceil(4096)).ok()? as usize;
        BUFFER.store(at, Ordering::Relaxed);
    }
    // SAFETY: FETCH_MAX bytes mapped for good, zeroed by the kernel; the shell has one
    // thread and only one `fetch` uses the slice at a time.
    Some(unsafe { core::slice::from_raw_parts_mut(at as *mut u8, FETCH_MAX) })
}

fn fetch(url: &str, file: &str) {
    if file.starts_with("sys/") {
        println!("{file}: system files are protected");
        return;
    }
    let Some(buffer) = fetch_buffer() else {
        println!("fetch: not enough memory");
        return;
    };
    let reply = match http::get(FS, url, buffer) {
        Ok(reply) => reply,
        Err(e) => {
            println!("fetch: {}", e.describe());
            return;
        }
    };
    println!("fetch: status {}, {} bytes", reply.status, reply.len);
    let body = &buffer[..reply.len];
    if file.is_empty() {
        write(body);
        if body.last().is_some_and(|&b| b != b'\n') {
            write(b"\n");
        }
    } else if reply.status != 200 {
        println!("fetch: not saved");
    } else {
        match io::write_file(FS, file, body) {
            Ok(()) => println!("fetch: saved as {file}"),
            Err(e) => println!("{file}: {}", describe(e)),
        }
    }
}

/// Whether a PIN is set, or `reset` to forget it.
fn pin(action: &str) {
    match action {
        "" => match pin_status(FS) {
            0 => println!("no PIN is set"),
            1 => println!("a PIN is set"),
            e => println!("pin: {}", describe(e)),
        },
        "reset" => match pin_reset(FS) {
            0 => println!("the PIN was removed"),
            e => println!("pin: {}", describe(e)),
        },
        _ => println!("usage: pin | pin reset"),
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
                if let Some(m) = packages::manifest(FS, path)
                    && !m.is_system()
                {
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
        ("net", _) => network(),
        ("ping" | "fetch", "") => println!("{verb}: which address?"),
        ("ping", _) => ping(name),
        ("fetch", _) => fetch(name, text),
        ("pkg", _) => pkg(name, text),
        ("pin", _) => pin(name),
        ("exit", _) => exit(0),
        ("erase", "everything") => report("erase", Err(erase(FS, b""))),
        ("erase", _) => println!("this removes all your files and apps: type erase everything"),
        ("update", _) => println!("update: {}", describe_update(install_update(FS))),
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
