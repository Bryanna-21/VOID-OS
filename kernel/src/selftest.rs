//! Boot-time self-test (boot argument `selftest`). Powers the machine off when finished.
use crate::fs::storage;
use crate::sched::cpu::{self, cpus_online, psci_conduit, tick_reload};
use crate::sched::sync::locked;
use crate::sched::{self, scheduler};
use crate::trap::{EXPECT_FAULT, FAULT_SEEN, FaultKind};
use crate::{arch, loader, mm as memory, poweroff};
use alloc::{boxed::Box, vec::Vec};
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering::*};
use nebula_core::abi::*;
use nebula_core::cap::{Cap, Object};
use nebula_core::frame::PAGE;
use nebula_core::sched::State;

static COUNT: [AtomicU64; 3] = [AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0)];
static LOW: AtomicU64 = AtomicU64::new(0);
static STOP: AtomicBool = AtomicBool::new(false);
static STOP_LOW: AtomicBool = AtomicBool::new(false);
static SLEEP_DELTA: AtomicU64 = AtomicU64::new(u64::MAX);
static SEEN_CPUS: AtomicU64 = AtomicU64::new(0);
static SHARED: AtomicU64 = AtomicU64::new(0);
static PASSES: AtomicU64 = AtomicU64::new(0);
static FAILS: AtomicU64 = AtomicU64::new(0);
static RO_PROBE: u64 = 0xdead_beef_cafe_f00d;
static mut XPROBE: [u32; 2] = [arch::RETURN_INSN, arch::RETURN_INSN];

extern "C" fn worker(i: usize) {
    while !STOP.load(Relaxed) {
        COUNT[i].fetch_add(1, Relaxed);
    }
}
extern "C" fn lowprio(_: usize) {
    while !STOP_LOW.load(Relaxed) {
        LOW.fetch_add(1, Relaxed);
    }
}
extern "C" fn sleeper(_: usize) {
    let t0 = ticks();
    sleep(10);
    SLEEP_DELTA.store(ticks() - t0, SeqCst);
}
extern "C" fn brief(_: usize) {}
extern "C" fn roamer(_: usize) {
    // Wait until every CPU is running one of us, so that the updates really contend.
    let deadline = arch::counter() + 200 * tick_reload();
    loop {
        SEEN_CPUS.fetch_or(1 << arch::cpu(), SeqCst);
        if SEEN_CPUS.load(SeqCst).count_ones() as usize >= cpus_online()
            || arch::counter() > deadline
        {
            break;
        }
    }
    for _ in 0..2000 {
        locked(|| {
            // Deliberately non-atomic read-modify-write: only the lock makes it exact.
            let v = SHARED.load(Relaxed);
            for _ in 0..200 {
                core::hint::spin_loop();
            }
            SHARED.store(v + 1, Relaxed);
        });
    }
}
#[inline(never)]
extern "C" fn text_probe() {}

fn ticks() -> u64 {
    arch::syscall(SYS_TICKS, 0) as u64
}
fn sleep(n: u64) {
    arch::syscall(SYS_SLEEP, n as usize);
}

fn check(name: &str, ok: bool) {
    if ok {
        PASSES.fetch_add(1, SeqCst);
        kprintln!("[ ok ] {name}");
    } else {
        FAILS.fetch_add(1, SeqCst);
        kprintln!("[FAIL] {name}");
    }
}

fn expect_fault(name: &str, kind: FaultKind, op: impl FnOnce()) {
    FAULT_SEEN.store(0, SeqCst);
    EXPECT_FAULT.store(true, SeqCst);
    op();
    EXPECT_FAULT.store(false, SeqCst);
    check(name, FAULT_SEEN.load(SeqCst) == kind as u64);
}

fn spawn(f: extern "C" fn(usize), arg: usize, prio: u8, affinity: u8) -> Option<usize> {
    locked(|| sched::spawn_kernel(f, arg, prio, affinity))
}

/// Wait (bounded) for a thread to finish.
fn join(id: usize) -> bool {
    for _ in 0..1000 {
        if locked(|| scheduler().threads[id].state) == State::Dead {
            return true;
        }
        sleep(1);
    }
    false
}

/// Free frames, not counting kernel stacks (kept once mapped).
fn balance() -> usize {
    locked(|| memory::frames().free_frames() + cpu::kernel_stack_frames())
}

fn memory_protection() {
    check("MMU and W^X controls are enabled", arch::protection_ok());
    expect_fault(
        "kernel write to .rodata faults",
        FaultKind::PermData,
        || {
            // SAFETY: deliberate permission fault, recovered by the trap handler.
            unsafe { core::ptr::write_volatile(&raw const RO_PROBE as usize as *mut u32, 0) }
        },
    );
    // SAFETY: reading a static.
    check(
        ".rodata unchanged",
        unsafe { core::ptr::read_volatile(&RO_PROBE) } == 0xdead_beef_cafe_f00d,
    );
    expect_fault("kernel write to .text faults", FaultKind::PermData, || {
        // SAFETY: deliberate permission fault, recovered by the trap handler.
        unsafe { core::ptr::write_volatile(text_probe as *const () as usize as *mut u32, 0) }
    });
    expect_fault(
        "kernel execute from .data faults",
        FaultKind::PermExec,
        || {
            // SAFETY: deliberate instruction abort; the handler returns to the caller.
            unsafe {
                let f: extern "C" fn() = core::mem::transmute(&raw const XPROBE as usize);
                f();
            }
        },
    );
    let (lo, _) = arch::kernel_stack(63);
    expect_fault(
        "kernel stack guard page is unmapped",
        FaultKind::Unmapped,
        || {
            // SAFETY: deliberate translation fault below a stack, recovered.
            unsafe { core::ptr::read_volatile((lo - 8) as *const u32) };
        },
    );
}

fn physical_memory() {
    let free0 = locked(|| memory::frames().free_frames());
    let p = locked(|| memory::frames().alloc_contig(8)).unwrap_or(0);
    check("frame alloc_contig(8)", p != 0 && p % PAGE == 0);
    if p != 0 {
        // SAFETY: 8 pages just allocated, identity-mapped RW.
        let s = unsafe { core::slice::from_raw_parts_mut(p as usize as *mut u32, 8 * 1024) };
        for (i, w) in s.iter_mut().enumerate() {
            *w = i as u32 ^ 0x5a5a;
        }
        check(
            "frame memory read/write",
            s.iter().enumerate().all(|(i, w)| *w == i as u32 ^ 0x5a5a),
        );
    }
    check(
        "frame free",
        locked(|| memory::frames().free_contig(p, 8)).is_ok(),
    );
    check(
        "frame double free rejected",
        locked(|| memory::frames().free_contig(p, 8)).is_err(),
    );
    check(
        "frame count restored",
        locked(|| memory::frames().free_frames()) == free0,
    );
    let ok = (0..100).all(|n| {
        let b = Box::new([n as u8; 1000]);
        let v: Vec<usize> = (0..n * 10).collect();
        b[999] == n as u8 && v.iter().sum::<usize>() == (n * 10) * (n * 10).saturating_sub(1) / 2
    });
    check("kernel heap: Box and Vec", ok);
}

fn scheduling() {
    // These checks are about one CPU's policy, so every thread is pinned to CPU 0.
    let w = [
        spawn(worker, 0, 5, 1),
        spawn(worker, 1, 5, 1),
        spawn(worker, 2, 5, 1),
    ];
    let s = spawn(sleeper, 0, 7, 1);
    let low = spawn(lowprio, 0, 1, 1);
    let ([Some(a), Some(b), Some(c)], Some(s), Some(low)) = (w, s, low) else {
        check("spawn scheduler test threads", false);
        return;
    };
    let (c0, t0) = (arch::counter(), ticks());
    sleep(30);
    let (c1, t1) = (arch::counter(), ticks());
    let reload = tick_reload();
    check(
        "sleep(30) wakes after 30 ticks",
        t1 - t0 >= 30 && t1 - t0 <= 31,
    );
    check(
        "30 ticks take at least 29 timer periods",
        c1 - c0 >= 29 * reload,
    );
    check(
        "3 non-yielding workers are all preempted in",
        COUNT.iter().all(|c| c.load(Relaxed) > 0),
    );
    let ran = locked(|| [a, b, c].map(|i| scheduler().threads[i].ran_ticks));
    check(
        "round-robin gives each worker >= 5 of 30 ticks",
        ran.iter().all(|&r| r >= 5),
    );
    check(
        "priority 1 thread starves while priority 5 runs",
        LOW.load(Relaxed) == 0,
    );
    check(
        "priority 7 sleeper wakes on time",
        join(s) && SLEEP_DELTA.load(SeqCst) <= 11,
    );
    STOP.store(true, SeqCst);
    check("workers return and exit", join(a) && join(b) && join(c));
    sleep(3);
    check(
        "low priority thread runs once higher ones are gone",
        LOW.load(Relaxed) > 0,
    );
    STOP_LOW.store(true, SeqCst);
    check("low priority thread exits", join(low));
}

fn multicore() {
    let n = cpus_online();
    let ids: Vec<_> = (0..16).filter_map(|_| spawn(roamer, 0, 5, 0xff)).collect();
    check(
        "16 unpinned threads finish",
        ids.len() == 16 && ids.iter().all(|&i| join(i)),
    );
    check(
        "threads ran on every online CPU",
        SEEN_CPUS.load(SeqCst).count_ones() as usize == n,
    );
    check(
        "kernel lock makes shared updates exact",
        SHARED.load(SeqCst) == 16 * 2000,
    );
}

fn reclamation() {
    let run = |k: usize| (0..k).all(|_| spawn(brief, 0, 5, 0xff).is_some_and(join));
    let warm = run(10);
    let before = balance();
    let churn = run(100);
    check(
        "100 thread lifetimes leak no frames",
        warm && churn && before == balance(),
    );
}

fn run_program() -> Option<usize> {
    let root = Cap {
        object: Object::Fs,
        rights: RIGHT_READ | RIGHT_WRITE | RIGHT_GRANT,
        offset: 0,
    };
    let pid = locked(|| loader::spawn_program(b"sys/selftest", 0, Some(root), 5)).ok()?;
    for _ in 0..3000 {
        if let sched::Wait::Done(s) = locked(|| sched::wait(pid, 0)) {
            return Some(s);
        }
        sleep(1);
    }
    None
}

fn user_space() {
    let first = run_program();
    check("the user-space tests succeed", first == Some(0));
    let before = balance();
    let again = run_program();
    check("they succeed a second time", again == Some(0));
    check(
        "processes, pages and tables are all reclaimed",
        before == balance(),
    );
    let free = locked(|| storage::fs().free_bytes()).unwrap_or(0);
    check("filesystem still has space", free > 50 * 1024);
}

pub extern "C" fn overflow(_: usize) {
    #[inline(never)]
    fn deep(n: u64) -> u64 {
        let mut pad = [0u64; 32];
        // SAFETY: a local; volatile keeps the frame alive.
        unsafe { core::ptr::write_volatile(&mut pad[(n % 32) as usize], n) };
        if n == u64::MAX {
            return 0;
        }
        let r = deep(n + 1);
        // SAFETY: a local; reading after the call prevents tail-call conversion.
        r + unsafe { core::ptr::read_volatile(&pad[0]) }
    }
    kprintln!("overflowing a kernel stack on purpose...");
    let v = deep(1);
    kprintln!("NEBULA-MOBILE SELFTEST: FAIL (survived, {v})");
    poweroff()
}

pub extern "C" fn supervisor(_: usize) {
    kprintln!("-- self-test --");
    memory_protection();
    physical_memory();
    scheduling();
    multicore();
    reclamation();
    user_space();
    for _ in 0..200 {
        arch::syscall(SYS_YIELD, 0);
    }
    let v = arch::psci(psci_conduit(), 0x8400_0000, [0; 3]);
    check("PSCI_VERSION reports >= 1.0", v != u32::MAX && v >> 16 >= 1);
    let (p, f) = (PASSES.load(SeqCst), FAILS.load(SeqCst));
    kprintln!("-- done: {p} passed, {f} failed --");
    kprintln!(
        "NEBULA-MOBILE SELFTEST: {}",
        if f == 0 { "PASS" } else { "FAIL" }
    );
    poweroff()
}
