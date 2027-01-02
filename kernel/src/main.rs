//! Nebula Mobile kernel: boot and subsystem initialisation.
#![cfg_attr(target_os = "none", no_std)]
#![cfg_attr(target_os = "none", no_main)]
#![allow(clippy::deref_addrof)]

/// The kernel needs a bare-metal target; on a host build there is nothing to run.
#[cfg(not(target_os = "none"))]
fn main() {
    eprintln!("build the kernel with ./build.sh and run it with ./run.sh");
}

#[cfg(target_os = "none")]
extern crate alloc;

#[cfg(target_os = "none")]
macro_rules! kprintln {
    ($($t:tt)*) => { $crate::console::print(format_args!("{}\n", format_args!($($t)*))) };
}

#[cfg(target_os = "none")]
mod apps;
#[cfg(target_os = "none")]
mod arch;
#[cfg(target_os = "none")]
mod console;
#[cfg(target_os = "none")]
mod drivers;
#[cfg(target_os = "none")]
mod fs;
#[cfg(target_os = "none")]
mod loader;
#[cfg(target_os = "none")]
mod mm;
#[cfg(target_os = "none")]
mod modem;
#[cfg(target_os = "none")]
mod net;
#[cfg(target_os = "none")]
mod sched;
#[cfg(target_os = "none")]
mod screenlock;
#[cfg(target_os = "none")]
mod selftest;
#[cfg(target_os = "none")]
mod ship;
#[cfg(target_os = "none")]
mod syscall;
#[cfg(target_os = "none")]
mod trap;

#[cfg(target_os = "none")]
pub use init::{die, fatal, poweroff, ram_mib, restart};

/// `kmain` and the order in which the subsystems come up.
#[cfg(target_os = "none")]
mod init {
    use crate::apps;
    use crate::arch::{self, Gic, RAM_BASE};
    use crate::console;
    use crate::drivers::{display, rtc};
    use crate::fs::storage;
    use crate::loader;
    use crate::mm::{self, frames};
    use crate::sched::{self, cpu, sync};
    use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
    use nebula_core::abi::*;
    use nebula_core::cap::{Cap, Object};
    use nebula_core::error::KernelError;
    use nebula_core::fdt::{self, BootInfo, GicKind};
    use nebula_core::frame::PAGE;

    const HEAP_BYTES: u64 = 16 << 20;
    /// How long a fatal error stays on the screen before power-off.
    const FATAL_SECONDS: u64 = 5;

    /// The bundled programs, installed as `sys/<name>` at boot.
    macro_rules! programs {
        ($($name:literal),*) => {
            [$((
                concat!("sys/", $name).as_bytes(),
                include_bytes!(concat!(env!("OUT_DIR"), "/", $name, ".elf")).as_slice(),
            )),*]
        };
    }
    static PROGRAMS: [(&[u8], &[u8]); 4] = programs!("init", "shell", "selftest", "probe");

    /// A package shipped with the system, to be installed by hand.
    static SAMPLE: (&[u8], &[u8]) = (
        b"sys/samples/dice.vpk",
        include_bytes!(concat!(env!("OUT_DIR"), "/dice.vpk")),
    );

    /// What EXILE Store offers until it is pointed at a server.
    static CATALOG: (&[u8], &[u8]) = (
        b"sys/store/catalog.txt",
        include_bytes!("../store-catalog.txt"),
    );

    static RAM_MIB: AtomicUsize = AtomicUsize::new(0);
    static DYING: AtomicBool = AtomicBool::new(false);

    pub fn ram_mib() -> usize {
        RAM_MIB.load(SeqCst)
    }

    pub fn poweroff() -> ! {
        let _ = arch::psci(cpu::psci_conduit(), 0x8400_0008, [0; 3]); // SYSTEM_OFF
        arch::park()
    }

    /// Start the machine again. Falls back to power-off if the firmware cannot.
    pub fn restart() -> ! {
        let _ = arch::psci(cpu::psci_conduit(), 0x8400_0009, [0; 3]); // SYSTEM_RESET
        poweroff()
    }

    /// Stop the machine after an error: show the log on the screen for a while, if there
    /// is a screen, then power off.
    pub fn die() -> ! {
        sync::LOCKING.store(false, SeqCst);
        // An error while reporting an error goes straight to power-off.
        if !DYING.swap(true, SeqCst) && console::fatal_screen() {
            let end = arch::counter() + FATAL_SECONDS * arch::timer_freq();
            while arch::counter() < end {
                core::hint::spin_loop();
            }
        }
        poweroff()
    }

    pub fn fatal(why: &str) -> ! {
        sync::LOCKING.store(false, SeqCst);
        kprintln!("NEBULA FATAL: {why}");
        die()
    }

    #[panic_handler]
    fn panic(info: &core::panic::PanicInfo<'_>) -> ! {
        sync::LOCKING.store(false, SeqCst);
        kprintln!("NEBULA PANIC: {info}");
        die()
    }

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

    /// Turn the MMU on and set up the frame allocator and the kernel heap.
    fn init_memory(dtb_ptr: usize, info: &BootInfo) {
        let mapped = match arch::mmu_init(info.mem_base, info.mem_size) {
            Ok(m) => m,
            Err(e) => fatal(e),
        };
        sync::LOCKING.store(true, SeqCst);
        RAM_MIB.store((mapped >> 20) as usize, SeqCst);
        kprintln!("mmu: on, {} MiB mapped", mapped >> 20);

        let base = (arch::image_end() + PAGE - 1) & !(PAGE - 1);
        let end = info.mem_base + mapped;
        // SAFETY: single-CPU boot; everything above the image is unused except the DTB
        // and reserved ranges, which are marked next.
        if !unsafe { mm::init(base, ((end - base) / PAGE) as usize) } {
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
        if !mm::heap_init(HEAP_BYTES) {
            fatal("no memory for the kernel heap");
        }
        kprintln!(
            "memory: {} MiB free, {} MiB kernel heap",
            (frames().free_frames() as u64 * PAGE) >> 20,
            HEAP_BYTES >> 20
        );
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

    fn init_interrupts(info: &BootInfo) {
        let gic = setup_gic(info.gic);
        gic.init_global();
        if let Err(e) = gic.init_cpu() {
            fatal(e);
        }
        let freq = arch::timer_freq();
        if freq < cpu::HZ {
            fatal("timer frequency not set by firmware");
        }
        // SAFETY: single-CPU boot.
        unsafe { cpu::set_interrupts(gic, freq / cpu::HZ) };
    }

    /// Start the screen, if the machine has one, and put the boot messages on it.
    fn init_display(info: &BootInfo) -> bool {
        let Some((w, h, touch)) = display::init(info) else {
            return false;
        };
        console::attach_screen();
        kprintln!(
            "display: {w}x{h}, {}",
            if touch { "touch" } else { "no touch input" }
        );
        true
    }

    /// Install a bundled program, rewriting it only if it differs.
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
            same = fs.read(f, i as u64 * 512, &mut buf) == Ok(chunk.len())
                && buf[..chunk.len()] == *chunk;
        }
        if !same && (fs.truncate(f).is_err() || fs.write(f, 0, data).is_err()) {
            fatal("cannot write a system file (disk full?)");
        }
    }

    /// Start `sys/init`, process 1. It gets the filesystem and, when there is one, the
    /// display, and starts everything else.
    fn start_init(screen: bool) -> Result<(), KernelError> {
        let all = RIGHT_READ | RIGHT_WRITE | RIGHT_GRANT;
        let cap = |object| Cap {
            object,
            rights: all,
            offset: 0,
        };
        // RIGHT_SYSTEM, RIGHT_NET and RIGHT_LOCK: init passes them on to the recovery
        // shell and the launcher.
        let fs = Cap {
            rights: all | RIGHT_SYSTEM | RIGHT_NET | RIGHT_LOCK,
            ..cap(Object::Fs)
        };
        let pid = loader::spawn_program(b"sys/init", 0, Some(fs), 5)?;
        if screen {
            // No thread runs until the boot CPU enables interrupts.
            let init = sched::slot(pid & 0xff)
                .as_mut()
                .ok_or(KernelError::NotFound)?;
            // RIGHT_CONTROL is what lets the launcher watch for the close gesture.
            init.caps.insert(Cap {
                rights: all | RIGHT_CONTROL | RIGHT_SYSTEM | RIGHT_NET | RIGHT_LOCK | RIGHT_PHONE,
                ..cap(Object::Display)
            })?;
        }
        Ok(())
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn kmain(dtb_ptr: usize) -> ! {
        arch::set_cpu(0);
        let info = read_dtb(dtb_ptr);
        if let Some(u) = info.uart.filter(|&u| u < RAM_BASE) {
            console::uart_init(u);
        }
        kprintln!(
            "Nebula Mobile {} ({}) - privilege level {}",
            env!("CARGO_PKG_VERSION"),
            arch::NAME,
            arch::privilege()
        );
        // SAFETY: single-CPU boot.
        unsafe { cpu::set_psci(info.psci) };
        kprintln!(
            "dtb: {} bytes  ram: {:#x}+{} MiB  cpus: {}  psci: {:?}",
            info.total_size,
            info.mem_base,
            info.mem_size >> 20,
            info.cpus,
            info.psci
        );
        init_memory(dtb_ptr, &info);
        init_interrupts(&info);
        if let Some(at) = info.rtc {
            rtc::init(at);
        }

        let args = &info.bootargs[..info.bootargs_len];
        let test: Option<extern "C" fn(usize)> = match args {
            b"selftest" => Some(crate::selftest::supervisor),
            b"overflow" => Some(crate::selftest::overflow),
            _ => None,
        };
        // The self-test measures memory use, so it runs without the screen. The stack
        // overflow test uses it, to show the fatal error screen.
        let screen = args != b"selftest" && init_display(&info);

        match storage::init(&info) {
            Ok(what) => kprintln!(
                "storage: {what}, {} KiB free",
                storage::fs().free_bytes().unwrap_or(0) / 1024
            ),
            Err(e) => {
                kprintln!("storage: {e}");
                fatal("no filesystem");
            }
        }
        crate::net::init(&info);
        crate::modem::init(&info);
        // Before anything of the system's is put back.
        if crate::ship::erase_if_asked().is_err() {
            fatal("could not finish erasing");
        }
        for (name, data) in PROGRAMS {
            install(name, data);
        }
        install(SAMPLE.0, SAMPLE.1);
        install(CATALOG.0, CATALOG.1);
        if apps::preinstall().is_err() {
            fatal("cannot install the system's apps (disk full?)");
        }

        match test {
            Some(entry) => {
                if sched::spawn_kernel(entry, 0, 9, 1).is_none() {
                    fatal("cannot start the first thread");
                }
            }
            None => {
                if let Err(e) = start_init(screen) {
                    kprintln!("init: {e}");
                    fatal("cannot start init");
                }
            }
        }
        // From here on programs may draw.
        console::release_screen();
        cpu::start_secondaries(&info);
        storage::mark_boot_ok();
        arch::timer_arm(cpu::tick_reload());
        cpu::idle()
    }
}
