//! Boot, secondary CPUs and trap handling.
use crate::arch::{self, Frame};
use crate::memory::{self, frames};
use crate::process::{self, sched};
use crate::virt::{self, Gic, RAM_BASE, TIMER_PPI};
use crate::{display, storage, sync, syscall};
use core::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::SeqCst};
use nebula_core::abi::*;
use nebula_core::fdt::{self, BootInfo, GicKind, PsciConduit};
use nebula_core::frame::PAGE;
use nebula_core::sched::MAX_CPUS;

pub const HZ: u64 = 100;
const HEAP_BYTES: u64 = 16 << 20;
static INIT_PROGRAM: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/init.elf"));
/// The launcher and the apps it starts.
macro_rules! programs {
    ($($name:literal),*) => {
        [$((
            concat!("sys/", $name).as_bytes(),
            include_bytes!(concat!(env!("OUT_DIR"), "/", $name, ".elf")),
        )),*]
    };
}
static APPS: [(&[u8], &[u8]); 6] = programs!("shell", "about", "files", "calc", "paint", "notes");
static PROBE_PROGRAM: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/probe.elf"));

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FaultKind {
    PermData = 1,
    PermExec = 2,
    Other = 3,
    Unmapped = 4,
}
pub enum Event {
    Irq,
    Syscall,
    Fault(FaultKind),
}

static mut GIC: Option<Gic> = None;
static mut PSCI: PsciConduit = PsciConduit::Absent;
static mut TICK_RELOAD: u64 = 0;
static mut ACTIVE: [u64; MAX_CPUS] = [0; MAX_CPUS];
static ONLINE: AtomicUsize = AtomicUsize::new(1);
static RAM_MIB: AtomicUsize = AtomicUsize::new(0);
pub static EXPECT_FAULT: AtomicBool = AtomicBool::new(false);
pub static FAULT_SEEN: AtomicU64 = AtomicU64::new(0);

pub fn psci_conduit() -> PsciConduit {
    // SAFETY: written once during single-CPU boot.
    unsafe { PSCI }
}
pub fn tick_reload() -> u64 {
    // SAFETY: written once during single-CPU boot.
    unsafe { TICK_RELOAD }
}
fn gic() -> Gic {
    // SAFETY: written during boot before IRQs or other CPUs are enabled.
    match unsafe { GIC } {
        Some(g) => g,
        None => fatal("interrupt before the interrupt controller was set up"),
    }
}
pub fn cpus_online() -> usize {
    ONLINE.load(SeqCst)
}
pub fn ram_mib() -> usize {
    RAM_MIB.load(SeqCst)
}

pub fn poweroff() -> ! {
    let _ = arch::psci(psci_conduit(), 0x8400_0008, [0; 3]); // SYSTEM_OFF
    arch::park()
}

pub fn fatal(why: &str) -> ! {
    kprintln!("NEBULA FATAL: {why}");
    poweroff()
}

/// Reached from the exception vectors when a kernel stack runs into its guard page.
#[unsafe(no_mangle)]
pub extern "C" fn kernel_stack_overflow() -> ! {
    sync::LOCKING.store(false, SeqCst);
    fatal("KERNEL STACK OVERFLOW (guard page hit)")
}

// ---- boot ----------------------------------------------------------------------------
fn read_dtb(dtb_ptr: usize) -> BootInfo {
    let dtb = dtb_ptr as u64;
    // The loader places it in the first GiB of RAM.
    let limit = RAM_BASE + (1 << 30);
    if !dtb.is_multiple_of(4) || dtb < RAM_BASE || dtb + 40 > limit {
        fatal("no usable device tree pointer");
    }
    // SAFETY: dtb is aligned and inside RAM (checked above).
    let total = u32::from_be(unsafe { core::ptr::read((dtb_ptr + 4) as *const u32) }) as u64;
    if !(40..=2 << 20).contains(&total) || dtb + total > limit {
        fatal("device tree size out of range");
    }
    if dtb + total > arch::image_start() && dtb < arch::image_end() {
        fatal("device tree overlaps the kernel image");
    }
    // SAFETY: range validated; the DTB is not modified during boot.
    let blob = unsafe { core::slice::from_raw_parts(dtb_ptr as *const u8, total as usize) };
    match fdt::parse(blob) {
        Ok(i) => i,
        Err(e) => {
            kprintln!("device tree error: {e:?}");
            fatal("device tree rejected");
        }
    }
}

fn setup_gic(kind: GicKind) -> Gic {
    let low = |a: u64| {
        if a == 0 || a >= RAM_BASE {
            fatal("GIC outside the mapped MMIO window");
        }
        a as usize
    };
    match kind {
        GicKind::V2 { dist, cpu } => Gic::V2 {
            dist: low(dist),
            cpu: low(cpu),
        },
        GicKind::V3 { dist, redist } if arch::HAS_GICV3 => Gic::V3 {
            dist: low(dist),
            redist: low(redist),
        },
        _ => fatal("unsupported interrupt controller"),
    }
}

/// Install the bundled programs, rewriting only those that differ.
fn install(name: &[u8], data: &[u8]) {
    let fs = storage::fs();
    let Ok(f) = fs.create(name) else {
        fatal("cannot create a system file")
    };
    let mut same = fs.size(f) == Ok(data.len() as u64);
    let mut buf = [0u8; 512];
    for (i, chunk) in data.chunks(512).enumerate() {
        if !same {
            break;
        }
        same =
            fs.read(f, i as u64 * 512, &mut buf) == Ok(chunk.len()) && buf[..chunk.len()] == *chunk;
    }
    if !same && (fs.truncate(f).is_err() || fs.write(f, 0, data).is_err()) {
        fatal("cannot write a system file (disk full?)");
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn kmain(dtb_ptr: usize) -> ! {
    arch::set_cpu(0);
    let info = read_dtb(dtb_ptr);
    if let Some(u) = info.uart.filter(|&u| u < RAM_BASE) {
        virt::uart_init(u);
    }
    kprintln!(
        "Nebula Mobile {} ({}) - privilege level {}",
        env!("CARGO_PKG_VERSION"),
        arch::NAME,
        arch::privilege()
    );
    // SAFETY: single-CPU boot.
    unsafe { PSCI = info.psci };
    kprintln!(
        "dtb: {} bytes  ram: {:#x}+{} MiB  cpus: {}  psci: {:?}",
        info.total_size,
        info.mem_base,
        info.mem_size >> 20,
        info.cpus,
        info.psci
    );
    let mapped = match arch::mmu_init(info.mem_base, info.mem_size) {
        Ok(m) => m,
        Err(e) => fatal(e),
    };
    sync::LOCKING.store(true, SeqCst);
    RAM_MIB.store((mapped >> 20) as usize, SeqCst);
    kprintln!("mmu: on, {} MiB mapped", mapped >> 20);

    let base = (arch::image_end() + PAGE - 1) & !(PAGE - 1);
    let end = info.mem_base + mapped;
    // SAFETY: single-CPU boot; everything above the image is unused except the DTB and
    // reserved ranges, which are marked next.
    if !unsafe { memory::init(base, ((end - base) / PAGE) as usize) } {
        fatal("frame bitmap");
    }
    let dtb = (dtb_ptr as u64, info.total_size as u64);
    for &(a, s) in [dtb].iter().chain(&info.reserved[..info.reserved_count]) {
        if a < base && a.saturating_add(s) > arch::image_start() {
            fatal("reserved memory overlaps the kernel");
        }
        let (a, e) = (a.max(base), a.saturating_add(s).min(end));
        if a < e {
            frames().reserve(a, e - a);
        }
    }
    if !memory::heap_init(HEAP_BYTES) {
        fatal("no memory for the kernel heap");
    }
    kprintln!(
        "memory: {} MiB free, {} MiB kernel heap",
        (frames().free_frames() as u64 * PAGE) >> 20,
        HEAP_BYTES >> 20
    );

    let g = setup_gic(info.gic);
    g.init_global();
    if let Err(e) = g.init_cpu() {
        fatal(e);
    }
    let freq = arch::timer_freq();
    if freq < HZ {
        fatal("timer frequency not set by firmware");
    }
    // SAFETY: single-CPU boot.
    unsafe {
        GIC = Some(g);
        TICK_RELOAD = freq / HZ;
    }
    match storage::init(&info) {
        Ok(what) => kprintln!(
            "storage: {what}, {} KiB free",
            storage::fs().free_blocks().unwrap_or(0) / 2
        ),
        Err(e) => fatal(e),
    }
    install(b"sys/init", INIT_PROGRAM);
    install(b"sys/probe", PROBE_PROGRAM);
    for (name, data) in APPS {
        install(name, data);
    }

    let args = &info.bootargs[..info.bootargs_len];
    let started = match args {
        b"selftest" => process::spawn_kernel(crate::selftest::supervisor, 0, 9, 1),
        b"overflow" => process::spawn_kernel(crate::selftest::overflow, 0, 9, 1),
        _ => {
            let root = nebula_core::cap::Cap {
                object: nebula_core::cap::Object::Fs,
                rights: RIGHT_READ | RIGHT_WRITE | RIGHT_GRANT,
                offset: 0,
            };
            start_shell(&info);
            process::spawn_program(b"sys/init", 0, Some(root), 5).ok()
        }
    };
    if started.is_none() {
        fatal("cannot start the first thread");
    }
    start_secondaries(&info);
    storage::mark_boot_ok();
    arch::timer_arm(tick_reload());
    idle()
}

/// The launcher, when there is a screen to show it on. It holds the display and the
/// filesystem, and passes each app only the part it needs.
fn start_shell(info: &BootInfo) {
    let Some((w, h, touch)) = display::init(info) else {
        return;
    };
    kprintln!(
        "display: {w}x{h}, {}",
        if touch { "touch" } else { "no touch input" }
    );
    let cap = |object, rights| nebula_core::cap::Cap {
        object,
        rights,
        offset: 0,
    };
    let all = RIGHT_READ | RIGHT_WRITE | RIGHT_GRANT;
    let files = cap(nebula_core::cap::Object::Fs, all);
    let screen = cap(nebula_core::cap::Object::Display, all);
    let started = process::spawn_program(b"sys/shell", 0, Some(files), 6)
        .ok()
        .and_then(|pid| process::slot(pid & 0xff).as_mut())
        .is_some_and(|p| p.caps.insert(screen) == Ok(DISPLAY_HANDLE));
    if !started {
        kprintln!("display: could not start the home screen");
    }
}

fn start_secondaries(info: &BootInfo) {
    if info.psci == PsciConduit::Absent {
        return;
    }
    let boot = arch::affinity();
    let mut next = 1;
    for &id in &info.cpu_ids[..(info.cpus as usize).min(MAX_CPUS)] {
        if id as u32 == boot || next >= MAX_CPUS {
            continue;
        }
        let before = ONLINE.load(SeqCst);
        let r = arch::start_cpu(psci_conduit(), id, next);
        if r != 0 {
            kprintln!("cpu {next}: firmware refused to start it ({})", r as i32);
            continue;
        }
        let deadline = arch::counter() + arch::timer_freq();
        while ONLINE.load(SeqCst) == before && arch::counter() < deadline {
            core::hint::spin_loop();
        }
        if ONLINE.load(SeqCst) == before {
            kprintln!("cpu {next}: did not come up");
        }
        next += 1;
    }
    kprintln!("cpus online: {}", cpus_online());
}

/// Entry of a secondary CPU, after the assembly stub has turned its MMU on.
#[unsafe(no_mangle)]
pub extern "C" fn ksecondary(index: usize) -> ! {
    arch::set_cpu(index);
    if let Err(e) = gic().init_cpu() {
        fatal(e);
    }
    ONLINE.fetch_add(1, SeqCst);
    arch::timer_arm(tick_reload());
    idle()
}

/// Each CPU's boot context becomes its idle thread.
fn idle() -> ! {
    arch::enable_irqs();
    loop {
        arch::wfi();
    }
}

// ---- traps ---------------------------------------------------------------------------
pub fn forget_space(cpu: usize) {
    // SAFETY: each CPU only touches its own entry, with the kernel lock held.
    unsafe { ACTIVE[cpu] = 0 };
}

/// Save the outgoing context, pick the next thread and install its address space.
pub fn reschedule(f: *mut Frame) -> *mut Frame {
    let cpu = arch::cpu();
    let sp = sched().switch(cpu, f as usize);
    let root = process::current().map_or(0, |p| p.root);
    // SAFETY: trap context with the kernel lock held.
    unsafe {
        if root != ACTIVE[cpu] {
            arch::activate(root);
            ACTIVE[cpu] = root;
        }
    }
    sp as *mut Frame
}

/// Takes the kernel lock; the assembly return path releases it.
pub fn on_trap(f: *mut Frame, ev: Event, from_user: bool) -> *mut Frame {
    sync::kernel_lock();
    // SAFETY: f is the frame the vector stub just pushed on the current kernel stack.
    let fr = unsafe { &mut *f };
    match ev {
        Event::Irq => {
            let g = gic();
            let id = g.ack();
            if id >= 1020 {
                return f; // spurious
            }
            if id == TIMER_PPI {
                arch::timer_arm(tick_reload());
                g.eoi(id);
                sched().tick(arch::cpu());
                return reschedule(f);
            }
            g.eoi(id);
            f
        }
        Event::Syscall => syscall::dispatch(f, fr, from_user),
        Event::Fault(kind) => {
            if from_user {
                // A faulting process is terminated; the kernel carries on.
                process::exit(STATUS_FAULT | kind as usize);
                return reschedule(f);
            }
            if kind != FaultKind::Other && EXPECT_FAULT.swap(false, SeqCst) {
                FAULT_SEEN.store(kind as u64, SeqCst);
                match kind {
                    FaultKind::PermExec => fr.return_to_caller(),
                    _ => fr.skip_instruction(),
                }
                return f;
            }
            sync::LOCKING.store(false, SeqCst);
            kprintln!("NEBULA FATAL: unexpected kernel exception");
            fr.describe();
            poweroff()
        }
    }
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo<'_>) -> ! {
    sync::LOCKING.store(false, SeqCst);
    kprintln!("NEBULA PANIC: {info}");
    poweroff()
}
