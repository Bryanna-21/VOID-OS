//! Process 1. The kernel gives it the whole filesystem and, if there is one, the screen.
//! It checks that the root filesystem holds the system programs, then runs the recovery
//! shell and the launcher as services: each is watched, started again if it stops, and
//! noted in the system log.
#![cfg_attr(target_os = "none", no_std, no_main)]
use libos::*;

const FS: usize = BOOT_HANDLE;
const DISPLAY: usize = DISPLAY_HANDLE;
const ALL: u32 = RIGHT_READ | RIGHT_WRITE | RIGHT_GRANT;
/// Restarts before giving up on a service that keeps stopping.
const RESTARTS: usize = 5;
/// A service that ran this long (in ticks) is healthy: its earlier stops are forgotten.
const HEALTHY: usize = 60 * 100;
/// How long a stopped service stays stopped before it is started again.
const PAUSE: usize = 100;

fn present(name: &str) -> bool {
    let h = open(FS, name, 0);
    if h < 0 {
        println!("init: {name} is missing: {}", io::describe(h));
        return false;
    }
    close(h as usize);
    true
}

/// The shell gets the filesystem as its handle 0, with the rights to manage the system, to
/// use the network and to reset a forgotten PIN.
fn start_shell() -> isize {
    spawn(
        FS,
        "sys/shell",
        FS,
        ALL | RIGHT_SYSTEM | RIGHT_NET | RIGHT_LOCK,
        0,
    )
}

fn start_launcher() -> isize {
    // The launcher alone may watch for the close gesture; it does not pass that on.
    let screen = ALL | RIGHT_CONTROL | RIGHT_SYSTEM | RIGHT_NET | RIGHT_LOCK | RIGHT_PHONE;
    launch(FS, "sys/pkg/launcher", &[(FS, ALL), (DISPLAY, screen)])
}

struct Service {
    name: &'static str,
    start: fn() -> isize,
    /// The running process, or a negative number when there is none.
    pid: isize,
    /// When it was started, or when it is to be started, in ticks.
    since: usize,
    stops: usize,
    abandoned: bool,
}

impl Service {
    fn new(name: &'static str, start: fn() -> isize) -> Service {
        Service {
            name,
            start,
            pid: -1,
            since: 0,
            stops: 0,
            abandoned: false,
        }
    }

    fn run(&mut self) {
        self.pid = (self.start)();
        self.since = ticks();
        if self.pid < 0 {
            println!(
                "init: cannot start {}: {}",
                self.name,
                io::describe(self.pid)
            );
            self.stopped(None);
        }
    }

    /// Decide what follows a stop, or a failure to start (no status).
    fn stopped(&mut self, status: Option<isize>) {
        self.pid = -1;
        if status.is_some() && ticks().wrapping_sub(self.since) >= HEALTHY {
            self.stops = 0;
        }
        let name = self.name;
        if self.stops == RESTARTS {
            self.abandoned = true;
            println!("init: giving up on {name}");
            log::event(FS, format_args!("{name} keeps stopping; given up"));
            return;
        }
        self.stops += 1;
        self.since = ticks() + PAUSE;
        if let Some(status) = status {
            println!("init: {name} stopped with {status}, starting it again");
            log::event(FS, format_args!("{name} stopped with {status}"));
        }
    }

    /// One look: has it stopped, or is it time to start it again?
    fn check(&mut self) {
        if self.abandoned {
            return;
        }
        if self.pid < 0 {
            if ticks() >= self.since {
                self.run();
            }
            return;
        }
        let status = try_wait(self.pid as usize);
        if status != E_AGAIN {
            self.stopped(Some(status));
        }
    }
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
    // Before anything is dated, so that the log is in the user's own time.
    if screen {
        settings::apply(FS, DISPLAY);
    }
    log::event(FS, format_args!("system started"));
    // The shell first, so that there is a way in if the launcher cannot run.
    let mut services = [
        present("sys/shell").then(|| Service::new("shell", start_shell)),
        (screen && present("sys/pkg/launcher")).then(|| Service::new("launcher", start_launcher)),
    ];
    for service in services.iter_mut().flatten() {
        service.run();
    }
    // Stay alive: ending would leave the machine with nothing in charge.
    loop {
        for service in services.iter_mut().flatten() {
            service.check();
        }
        sleep(10);
    }
}

entry!(main);

#[cfg(not(target_os = "none"))]
fn main() {}
