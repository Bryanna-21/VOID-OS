//! Exercises the whole system call surface from user space. Run at boot by the kernel's
//! self-test, and by the shell's `test` command.
#![cfg_attr(target_os = "none", no_std, no_main)]
use libos::*;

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

fn renaming(t: &mut Tally) {
    let fs = BOOT_HANDLE;
    let made = io::write_file(fs, "selftest.a", b"moved").is_ok();
    let held = open(fs, "selftest.a", 0);
    t.check(
        "a file can be renamed",
        made && rename(fs, "selftest.a", "selftest.b") == 0 && open(fs, "selftest.a", 0) == E_NOENT,
    );
    let mut got = [0u8; 8];
    t.check(
        "an open handle follows the file",
        read(held as usize, &mut got) == 5 && &got[..5] == b"moved",
    );
    close(held as usize);
    t.check(
        "a copy never replaces a file",
        io::copy_file(fs, "selftest.b", "selftest.c").is_ok()
            && io::copy_file(fs, "selftest.b", "selftest.c").is_err()
            && rename(fs, "selftest.b", "selftest.c") == E_INVAL,
    );
    t.check(
        "nobody may change a system program",
        open(fs, "sys/probe", OPEN_WRITE) == E_PERM
            && remove(fs, "sys/probe") == E_PERM
            && rename(fs, "sys/probe", "selftest.d") == E_PERM
            && rename(fs, "selftest.b", "sys/probe2") == E_PERM,
    );
    remove(fs, "selftest.b");
    remove(fs, "selftest.c");
}

fn clock(t: &mut Tally) {
    let now = time();
    t.check("the clock gives a time after 2025", now.utc > 1_767_000_000);
    t.check(
        "only the display's holder sets the clock style",
        set_clock(BOOT_HANDLE, 0, 24, 0) == E_PERM
            && call(SYS_TIME, [0x4008_0000, 0, 0, 0, 0]) == E_FAULT,
    );
}

/// The test is given the whole filesystem, but not the right to manage the system.
fn system(t: &mut Tally) {
    t.check(
        "without the system right there is no process list",
        matches!(process(BOOT_HANDLE, 0), Err(E_PERM)),
    );
    t.check(
        "without the system right there is no restart or power off",
        power(BOOT_HANDLE, POWER_RESTART) == E_PERM && power(BOOT_HANDLE, POWER_OFF) == E_PERM,
    );
}

fn installing(t: &mut Tally) {
    t.check(
        "without the system right no app can be installed or removed",
        install(BOOT_HANDLE, "sys/samples/dice.vpk") == E_PERM
            && uninstall(BOOT_HANDLE, "dice") == E_PERM,
    );
}

fn killing(t: &mut Tally) {
    let killed = STATUS_KILLED as isize;
    let free = info(INFO_FREE_PAGES);
    let start = |mode| spawn(FS, "sys/probe", NO_HANDLE, 0, mode);
    let busy = start(12) as usize;
    let asleep = start(13) as usize;
    sleep(10);
    t.check(
        "a running child is reported as running",
        try_wait(busy) == E_AGAIN,
    );
    t.check(
        "a busy child can be killed",
        kill(busy) == 0 && wait(busy) == killed,
    );
    t.check(
        "a sleeping child can be killed",
        kill(asleep) == 0 && wait(asleep) == killed,
    );
    // Its child, the grandchild here, is given the filesystem so that it can spawn.
    let parent = spawn(FS, "sys/probe", FS, RIGHT_READ | RIGHT_GRANT, 14) as usize;
    sleep(10);
    t.check(
        "a waiting child and its own child can be killed",
        kill(parent) == 0 && wait(parent) == killed,
    );
    t.check(
        "only a running child can be killed",
        kill(busy) == E_NOENT && kill(info(INFO_PID)) == E_NOENT && kill(1) == E_NOENT,
    );
    sleep(5);
    // Kernel stacks stay mapped once made, but the slots used here had theirs already.
    t.check(
        "killing frees all the memory",
        info(INFO_FREE_PAGES) == free,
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
        "selftest: pid {}, {} cpu(s), {} MiB RAM",
        info(INFO_PID),
        info(INFO_NCPU),
        info(INFO_RAM_MIB)
    );
    memory(&mut t);
    pointers(&mut t);
    files(&mut t);
    processes(&mut t);
    killing(&mut t);
    clock(&mut t);
    system(&mut t);
    installing(&mut t);
    renaming(&mut t);
    ipc(&mut t);
    println!("selftest: {} passed, {} failed", t.0, t.1);
    t.1
}

/// Exit status 0 if everything passed. Needs the whole filesystem at handle 0.
fn main(_: usize) -> usize {
    run_tests()
}

entry!(main);

#[cfg(not(target_os = "none"))]
fn main() {}
