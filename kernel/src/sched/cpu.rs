//! Per-CPU state: kernel stacks, the running address space, the timer tick and the
//! interrupt controller, and bringing up the other CPUs.
use crate::arch::{self, Frame, Gic};
use crate::mm;
use crate::sched;
use core::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use nebula_core::fdt::{BootInfo, PsciConduit};
use nebula_core::sched::{MAX_CPUS, MAX_THREADS};

pub const HZ: u64 = 100;
pub const KSTACK_PAGES: usize = 4;

static mut GIC: Option<Gic> = None;
static mut PSCI: PsciConduit = PsciConduit::Absent;
static mut TICK_RELOAD: u64 = 0;
static mut ACTIVE: [u64; MAX_CPUS] = [0; MAX_CPUS];
static mut STACK_MAPPED: [bool; MAX_THREADS] = [false; MAX_THREADS];
static ONLINE: AtomicUsize = AtomicUsize::new(1);

/// # Safety
/// During single-CPU boot only.
pub unsafe fn set_psci(conduit: PsciConduit) {
    // SAFETY: no other CPU is running yet.
    unsafe { PSCI = conduit };
}
/// # Safety
/// During single-CPU boot, before interrupts are enabled.
pub unsafe fn set_interrupts(gic: Gic, tick_reload: u64) {
    // SAFETY: no other CPU is running yet and no interrupt can arrive.
    unsafe {
        GIC = Some(gic);
        TICK_RELOAD = tick_reload;
    }
}
pub fn psci_conduit() -> PsciConduit {
    // SAFETY: written once during single-CPU boot.
    unsafe { PSCI }
}
pub fn tick_reload() -> u64 {
    // SAFETY: written once during single-CPU boot.
    unsafe { TICK_RELOAD }
}
pub fn gic() -> Gic {
    // SAFETY: written during boot before IRQs or other CPUs are enabled.
    match unsafe { GIC } {
        Some(g) => g,
        None => crate::fatal("interrupt before the interrupt controller was set up"),
    }
}
pub fn cpus_online() -> usize {
    ONLINE.load(SeqCst)
}

/// Map (once) and clear the guarded kernel stack of thread slot `id`, and return where
/// its first trap frame goes.
pub fn prepare_stack(id: usize) -> Option<usize> {
    // SAFETY: serialised by the kernel lock.
    let mapped = unsafe { &mut (&mut *(&raw mut STACK_MAPPED))[id] };
    if !*mapped {
        let block = mm::frames().alloc_contig(KSTACK_PAGES)?;
        arch::map_kernel_stack(id, block);
        *mapped = true;
    }
    let (lo, hi) = arch::kernel_stack(id);
    // SAFETY: this stack belongs to a free slot, so no CPU is using it.
    unsafe { core::ptr::write_bytes(lo as *mut u8, 0, hi - lo) };
    Some(hi - arch::FRAME_BYTES)
}
/// Frames held by kernel stacks, which stay mapped once made.
pub fn kernel_stack_frames() -> usize {
    // SAFETY: serialised by the kernel lock.
    let m = unsafe { &*(&raw const STACK_MAPPED) };
    m.iter().filter(|&&b| b).count() * KSTACK_PAGES
}

/// Reached from the exception vectors when a kernel stack runs into its guard page.
#[unsafe(no_mangle)]
pub extern "C" fn kernel_stack_overflow() -> ! {
    crate::fatal("KERNEL STACK OVERFLOW (guard page hit)")
}

pub fn forget_space(cpu: usize) {
    // SAFETY: each CPU only touches its own entry, with the kernel lock held.
    unsafe { ACTIVE[cpu] = 0 };
}

/// Save the outgoing context, pick the next thread and install its address space.
pub fn reschedule(f: *mut Frame) -> *mut Frame {
    let cpu = arch::cpu();
    let sp = sched::scheduler().switch(cpu, f as usize);
    let root = sched::current().map_or(0, |p| p.root);
    // SAFETY: trap context with the kernel lock held.
    unsafe {
        if root != ACTIVE[cpu] {
            arch::activate(root);
            ACTIVE[cpu] = root;
        }
    }
    sp as *mut Frame
}

pub fn start_secondaries(info: &BootInfo) {
    if info.psci == PsciConduit::Absent {
        return;
    }
    let boot = arch::affinity();
    let mut next = 1;
    for &id in &info.cpu_ids[..(info.cpus as usize).min(MAX_CPUS)] {
        if id as u32 == boot || next >= MAX_CPUS {
            continue;
        }
        let before = cpus_online();
        let r = arch::start_cpu(psci_conduit(), id, next);
        if r != 0 {
            kprintln!("cpu {next}: firmware refused to start it ({})", r as i32);
            continue;
        }
        let deadline = arch::counter() + arch::timer_freq();
        while cpus_online() == before && arch::counter() < deadline {
            core::hint::spin_loop();
        }
        if cpus_online() == before {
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
        crate::fatal(e);
    }
    ONLINE.fetch_add(1, SeqCst);
    arch::timer_arm(tick_reload());
    idle()
}

/// Each CPU's boot context becomes its idle thread.
pub fn idle() -> ! {
    arch::enable_irqs();
    loop {
        arch::wfi();
    }
}
