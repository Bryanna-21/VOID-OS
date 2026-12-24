//! The first program. Exercises the whole system call surface; `run_tests` returns the
//! number of failures. This is the place where a shell or service manager will go.
#![cfg_attr(target_os = "none", no_std, no_main)]
use nebula_user::*;

const FS: usize = BOOT_HANDLE;
const ALL: u32 = RIGHT_READ | RIGHT_WRITE | RIGHT_GRANT;

struct Tally(usize, usize);
impl Tally {
    fn check(&mut self, name: &str, ok: bool) {
        if ok {
            self.0 += 1;
            println!("[ ok ] user: {name}");
        } else {
            self.1 += 1;
            println!("[FAIL] user: {name}");
        }
    }
}

fn run_probe(mode: usize) -> isize {
    let pid = spawn(FS, "sys/probe", NO_HANDLE, 0, mode);
    if pid < 0 { pid } else { wait(pid as usize) }
}

fn memory(t: &mut Tally) {
    let free = info(INFO_FREE_PAGES);
    let p = map(64);
    t.check("map 64 pages", p.is_ok());
    if let Ok(p) = p {
        // SAFETY: 64 pages just mapped for this process.
        let s = unsafe { core::slice::from_raw_parts_mut(p as *mut u32, 64 * 1024) };
        t.check("new memory is zeroed", s.iter().all(|&w| w == 0));
        for (i, w) in s.iter_mut().enumerate() {
            *w = i as u32 ^ 0xa5a5;
        }
        t.check(
            "mapped memory holds data",
            s.iter().enumerate().all(|(i, w)| *w == i as u32 ^ 0xa5a5),
        );
    }
    t.check(
        "free page count went down",
        info(INFO_FREE_PAGES) + 64 <= free,
    );
    t.check("oversized map refused", map(1 << 20).is_err());
}

fn pointers(t: &mut Tally) {
    let bad = |ptr: usize| call(SYS_WRITE, [ptr, 16, 0, 0, 0]) == E_FAULT;
    t.check(
        "write rejects kernel, null and wild pointers",
        bad(0x4008_0000) && bad(0) && bad(usize::MAX - 4),
    );
    let ep = endpoint() as usize;
    let text = pointers as *const () as usize;
    t.check(
        "kernel will not write into read-only user memory",
        call(SYS_RECV, [ep, text, 0, 0, 0]) == E_FAULT,
    );
    close(ep);
    t.check(
        "display calls need the display handle",
        call(SYS_SCREEN, [FS, 0, 0, 0, 0]) == E_BADH
            && call(SYS_BLIT, [FS, 0, 0, 1 << 16 | 1, 0]) == E_BADH
            && call(SYS_TOUCH, [14, 0, 0, 0, 0]) == E_BADH,
    );
    t.check("unknown call rejected", call(999, [0; 5]) == E_INVAL);
    t.check("bad handle rejected", close(14) == E_BADH);
}

fn files(t: &mut Tally) {
    // A counter that survives reboots when there is a real disk.
    let h = open(FS, "boot-count", OPEN_CREATE | OPEN_WRITE);
    let mut n = [0u8; 4];
    if h >= 0 {
        let h = h as usize;
        read(h, &mut n);
        let count = u32::from_le_bytes(n) + 1;
        seek(h, 0);
        fwrite(h, &count.to_le_bytes());
        close(h);
        println!("boot count: {count}");
    }
    t.check("open boot counter", h >= 0);

    let h = open(FS, "notes/a", OPEN_CREATE | OPEN_WRITE | OPEN_TRUNC);
    t.check("create file", h >= 0);
    let h = h as usize;
    let mut data = [0u8; 3000];
    for (i, b) in data.iter_mut().enumerate() {
        *b = (i % 253) as u8;
    }
    t.check("write file", fwrite(h, &data) == 3000);
    seek(h, 0);
    let mut back = [0u8; 3000];
    t.check("read it back", read(h, &mut back) == 3000 && back == data);
    t.check("end of file", read(h, &mut back) == 0);
    close(h);
    let r = open(FS, "notes/a", 0) as usize;
    t.check("read-only handle cannot write", fwrite(r, b"x") == E_PERM);
    close(r);
    let mut name = [0u8; NAME_MAX];
    let mut found = false;
    for i in 0.. {
        let len = list(FS, i, &mut name);
        if len < 0 {
            break;
        }
        found |= &name[..len as usize] == b"notes/a";
    }
    t.check("list shows the file", found);
    t.check("remove file", remove(FS, "notes/a") == 0);
    t.check("removed file is gone", open(FS, "notes/a", 0) == E_NOENT);
}

fn processes(t: &mut Tally) {
    let killed = |m| {
        let s = run_probe(m);
        s >= 0 && s as usize & STATUS_FAULT != 0
    };
    t.check("child exit status", run_probe(7) == 42);
    t.check("kernel memory read kills the child", killed(2));
    t.check("code write kills the child", killed(3));
    t.check("stack execute kills the child", killed(4));
    t.check("privileged instruction kills the child", killed(5));
    t.check("stack overflow kills the child", killed(6));
    t.check("null dereference kills the child", killed(9));
    t.check("constant write kills the child", killed(10));
    t.check(
        "missing program",
        spawn(FS, "sys/none", NO_HANDLE, 0, 0) == E_NOENT,
    );
    let bad = open(FS, "not-elf", OPEN_CREATE | OPEN_WRITE) as usize;
    fwrite(bad, b"this is not a program");
    close(bad);
    t.check(
        "non-program refused",
        spawn(FS, "not-elf", NO_HANDLE, 0, 0) == E_EXEC,
    );
    remove(FS, "not-elf");
    t.check("cannot wait for a stranger", wait(1) == E_NOENT);

    let pid = spawn(FS, "sys/probe", FS, RIGHT_READ, 11);
    t.check(
        "child given a read-only filesystem cannot create",
        pid >= 0 && wait(pid as usize) == 1,
    );

    let mut pids = [0isize; 12];
    for p in &mut pids {
        *p = spawn(FS, "sys/probe", NO_HANDLE, 0, 8);
    }
    t.check(
        "12 busy processes all finish",
        pids.iter().all(|&p| p >= 0 && wait(p as usize) == 7),
    );
}

fn ipc(t: &mut Tally) {
    let server = endpoint() as usize;
    let reply = endpoint() as usize;
    let pid = spawn(FS, "sys/probe", server, RIGHT_READ, 1);
    t.check("start server with a receive-only handle", pid >= 0);
    let mut ok = true;
    for i in 0..50u8 {
        let msg = [i; MSG_BYTES];
        let mut back = [0; MSG_BYTES];
        ok &= send(server, &msg, reply, RIGHT_WRITE) == 0;
        ok &= recv(reply, &mut back) == NO_HANDLE as isize && back == [i + 1; MSG_BYTES];
    }
    t.check("50 request/reply round trips with capability transfer", ok);
    let mut back = [0; MSG_BYTES];
    send(server, &[0xff; MSG_BYTES], reply, RIGHT_WRITE);
    recv(reply, &mut back);
    t.check("server exits cleanly", wait(pid as usize) == 51);
    t.check(
        "receive with no possible sender fails",
        recv(reply, &mut back) == E_PEER,
    );
    let weak = endpoint() as usize;
    send(server, &back, weak, RIGHT_WRITE);
    let got = recv(server, &mut back) as usize;
    t.check(
        "a transferred handle cannot gain rights",
        recv(got, &mut back) == E_PERM && send(server, &back, got, ALL) == E_PERM,
    );
    for h in [server, reply, weak, got] {
        close(h);
    }
}

fn run_tests() -> usize {
    let mut t = Tally(0, 0);
    println!(
        "init: pid {}, {} cpu(s), {} MiB RAM",
        info(INFO_PID),
        info(INFO_NCPU),
        info(INFO_RAM_MIB)
    );
    memory(&mut t);
    pointers(&mut t);
    files(&mut t);
    processes(&mut t);
    ipc(&mut t);
    println!("init: {} passed, {} failed", t.0, t.1);
    t.1
}

/// arg 1: run the tests and exit. arg 0 (normal boot): report, then a minimal console.
fn main(arg: usize) -> usize {
    if arg == 1 {
        return run_tests();
    }
    println!("Nebula init ready. Commands: ls, test, ticks");
    let mut line = [0u8; 32];
    let mut len = 0;
    loop {
        let mut c = [0u8; 1];
        if console_read(&mut c) != 1 {
            sleep(2);
            continue;
        }
        if c[0] != b'\r' && c[0] != b'\n' {
            if len < line.len() {
                line[len] = c[0];
                len += 1;
                write(&c);
            }
            continue;
        }
        write(b"\n");
        match &line[..len] {
            b"ls" => {
                let mut name = [0u8; NAME_MAX];
                let mut i = 0;
                loop {
                    let n = list(FS, i, &mut name);
                    if n < 0 {
                        break;
                    }
                    write(&name[..n as usize]);
                    write(b"\n");
                    i += 1;
                }
            }
            b"test" => {
                run_tests();
            }
            b"ticks" => println!("{}", ticks()),
            b"" => {}
            _ => println!("unknown command"),
        }
        len = 0;
    }
}

entry!(main);

#[cfg(not(target_os = "none"))]
fn main() {}
