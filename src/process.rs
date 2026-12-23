//! Threads and processes. Everything here requires the kernel lock.
use crate::arch::{self, Frame};
use crate::{memory, storage};
use alloc::boxed::Box;
use alloc::vec;
use nebula_core::abi::*;
use nebula_core::cap::{Cap, Table};
use nebula_core::elf;
use nebula_core::frame::PAGE;
use nebula_core::ipc::Endpoints;
use nebula_core::pt::Kind;
use nebula_core::sched::{MAX_THREADS, Scheduler};

pub const KSTACK_PAGES: usize = 4;
const USTACK_PAGES: u64 = 4;
/// Memory one process may hold.
const PAGE_QUOTA: usize = 8192;
const MAX_PROGRAM: u64 = 1 << 20;

pub struct Process {
    pub pid: usize,
    pub parent: usize,
    /// Physical address of the top-level page table.
    pub root: u64,
    pub caps: Table,
    pub pages: usize,
    /// Next address handed out by SYS_MAP.
    pub next: u64,
}

pub static mut SCHED: Scheduler = Scheduler::new();
pub static mut ENDPOINTS: Endpoints = Endpoints::new();
static mut PROCS: [Option<Box<Process>>; MAX_THREADS] = [const { None }; MAX_THREADS];
static mut STACK_MAPPED: [bool; MAX_THREADS] = [false; MAX_THREADS];
/// (pid, parent pid, status) of recently finished processes.
static mut EXITS: [(usize, usize, usize); MAX_THREADS] = [(0, 0, 0); MAX_THREADS];
static mut EXIT_AT: usize = 0;
static mut SEQUENCE: usize = 0;

pub fn sched() -> &'static mut Scheduler {
    // SAFETY: serialised by the kernel lock.
    unsafe { &mut *(&raw mut SCHED) }
}
pub fn endpoints() -> &'static mut Endpoints {
    // SAFETY: serialised by the kernel lock.
    unsafe { &mut *(&raw mut ENDPOINTS) }
}
pub fn slot(id: usize) -> &'static mut Option<Box<Process>> {
    // SAFETY: serialised by the kernel lock.
    unsafe { &mut (&mut *(&raw mut PROCS))[id] }
}
pub fn current_id() -> usize {
    sched().current[arch::cpu()]
}
pub fn current() -> Option<&'static mut Process> {
    slot(current_id()).as_deref_mut()
}
pub fn kernel_stack_frames() -> usize {
    // SAFETY: serialised by the kernel lock.
    let m = unsafe { &*(&raw const STACK_MAPPED) };
    m.iter().filter(|&&b| b).count() * KSTACK_PAGES
}

extern "C" fn thread_exit() -> ! {
    loop {
        arch::syscall(SYS_EXIT, 0);
    }
}

/// Reserve a thread slot with a mapped, guarded kernel stack and an initial frame. The
/// thread is Blocked until the caller has finished setting it up.
fn new_thread(prio: u8, affinity: u8) -> Option<(usize, usize)> {
    let id = sched().spawn(0, prio, affinity)?;
    sched().threads[id].state = nebula_core::sched::State::Free;
    // SAFETY: serialised by the kernel lock.
    let mapped = unsafe { &mut (&mut *(&raw mut STACK_MAPPED))[id] };
    if !*mapped {
        let block = memory::frames().alloc_contig(KSTACK_PAGES)?;
        arch::map_kernel_stack(id, block);
        *mapped = true;
    }
    let (lo, hi) = arch::kernel_stack(id);
    // SAFETY: this stack belongs to a free slot, so no CPU is using it.
    unsafe { core::ptr::write_bytes(lo as *mut u8, 0, hi - lo) };
    Some((id, hi - arch::FRAME_BYTES))
}

fn start(id: usize, frame: usize) {
    sched().threads[id].sp = frame;
    sched().threads[id].state = nebula_core::sched::State::Ready;
}

pub fn spawn_kernel(
    entry: extern "C" fn(usize),
    arg: usize,
    prio: u8,
    affinity: u8,
) -> Option<usize> {
    let (id, fp) = new_thread(prio, affinity)?;
    // SAFETY: fp is inside the new thread's stack.
    unsafe {
        (*(fp as *mut Frame)).init(
            entry as *const () as usize,
            arg,
            thread_exit as *const () as usize,
            None,
        )
    };
    start(id, fp);
    Some(id)
}

/// Map a fresh zeroed page into `p` and return its physical address.
pub fn map_page(p: &mut Process, va: u64, kind: Kind) -> Result<u64, isize> {
    if p.pages >= PAGE_QUOTA {
        return Err(E_NOMEM);
    }
    let pa = memory::zeroed_frame().ok_or(E_NOMEM)?;
    if !arch::map_user(p.root, va, pa, kind) {
        let _ = memory::frames().free_contig(pa, 1);
        return Err(E_NOMEM);
    }
    p.pages += 1;
    Ok(pa)
}

fn load(p: &mut Process, image: &[u8]) -> Result<u64, isize> {
    let elf = elf::parse(
        image,
        arch::ELF_CLASS64,
        arch::ELF_MACHINE,
        arch::USER_BASE,
        arch::USER_HEAP,
    )
    .map_err(|_| E_EXEC)?;
    for s in &elf.segments[..elf.count] {
        let kind = match (s.exec, s.write) {
            (true, _) => Kind::UserText,
            (false, true) => Kind::UserData,
            (false, false) => Kind::UserRodata,
        };
        let mut va = s.vaddr & !(PAGE - 1);
        while va < s.vaddr + s.mem_size {
            let pa = map_page(p, va, kind)?;
            let lo = va.max(s.vaddr);
            let hi = (va + PAGE).min(s.vaddr + s.file_size);
            if lo < hi {
                let src = &image[(s.offset + lo - s.vaddr) as usize..][..(hi - lo) as usize];
                // SAFETY: inside the fresh frame, which is identity mapped.
                unsafe {
                    core::ptr::copy_nonoverlapping(
                        src.as_ptr(),
                        (pa + (lo - va)) as usize as *mut u8,
                        src.len(),
                    )
                };
            }
            if s.exec {
                arch::sync_icache(pa as usize, PAGE as usize);
            }
            va += PAGE;
        }
    }
    for i in 1..=USTACK_PAGES {
        map_page(p, arch::USER_END - i * PAGE, Kind::UserData)?;
    }
    Ok(elf.entry)
}

/// Start the program stored as `name`; `give` becomes its handle 0. Returns the pid.
pub fn spawn_program(name: &[u8], arg: usize, give: Option<Cap>, prio: u8) -> Result<usize, isize> {
    let fs = storage::fs();
    let file = fs.lookup(name).map_err(|_| E_NOENT)?;
    let size = fs.size(file).map_err(|_| E_IO)?;
    if size == 0 || size > MAX_PROGRAM {
        return Err(E_EXEC);
    }
    let mut image = vec::Vec::new();
    image
        .try_reserve_exact(size as usize)
        .map_err(|_| E_NOMEM)?;
    image.resize(size as usize, 0);
    fs.read(file, 0, &mut image).map_err(|_| E_IO)?;

    let root = arch::new_space().ok_or(E_NOMEM)?;
    let mut p = Box::new(Process {
        pid: 0,
        parent: current().map_or(0, |c| c.pid),
        root,
        caps: Table::new(),
        pages: 0,
        next: arch::USER_HEAP,
    });
    let started = load(&mut p, &image).and_then(|entry| {
        let (id, fp) = new_thread(prio, 0xff).ok_or(E_NOMEM)?;
        Ok((entry, id, fp))
    });
    let (entry, id, fp) = match started {
        Ok(v) => v,
        Err(e) => {
            arch::destroy_space(root);
            return Err(e);
        }
    };
    if let Some(c) = give {
        endpoints().retain(&c);
        p.caps.insert(c)?;
    }
    // SAFETY: serialised by the kernel lock.
    unsafe {
        SEQUENCE = (SEQUENCE + 1) & 0xf_ffff;
        p.pid = SEQUENCE << 8 | id;
        (*(fp as *mut Frame)).init(entry as usize, arg, 0, Some(arch::USER_END));
    }
    let pid = p.pid;
    *slot(id) = Some(p);
    start(id, fp);
    Ok(pid)
}

/// End the current thread. A process's memory and handles are released at once.
pub fn exit(status: usize) {
    let id = current_id();
    if let Some(p) = slot(id).take() {
        for c in p.caps.iter() {
            endpoints().release(c);
        }
        // Leave the address space before freeing it.
        arch::activate(0);
        crate::kernel::forget_space(arch::cpu());
        arch::destroy_space(p.root);
        // SAFETY: serialised by the kernel lock.
        unsafe {
            EXITS[EXIT_AT % MAX_THREADS] = (p.pid, p.parent, status);
            EXIT_AT += 1;
        }
    }
    sched().exit_current(arch::cpu());
    sched().wake_blocked();
}

pub enum Wait {
    Done(usize),
    Running,
    Unknown,
}

/// Only the parent may wait; the kernel (parent 0) may wait for anything.
pub fn wait(pid: usize, caller: usize) -> Wait {
    let allowed = |parent: usize| caller == 0 || parent == caller;
    let id = pid & 0xff;
    if id < MAX_THREADS
        && let Some(p) = slot(id)
        && p.pid == pid
    {
        return if allowed(p.parent) {
            Wait::Running
        } else {
            Wait::Unknown
        };
    }
    // SAFETY: serialised by the kernel lock.
    let exits = unsafe { &*(&raw const EXITS) };
    exits
        .iter()
        .find(|e| e.0 == pid && pid != 0 && allowed(e.1))
        .map_or(Wait::Unknown, |e| Wait::Done(e.2))
}

/// Copy between kernel memory and the current process, checking every page against its
/// page table. `to_user` additionally requires the pages to be user-writable.
fn copy(va: u64, buf: *mut u8, len: usize, to_user: bool) -> Result<(), isize> {
    let p = current().ok_or(E_FAULT)?;
    if va.checked_add(len as u64).is_none() {
        return Err(E_FAULT);
    }
    let mut done = 0;
    while done < len {
        let at = va + done as u64;
        let (pa, writable) = arch::translate_user(p.root, at).ok_or(E_FAULT)?;
        if to_user && !writable {
            return Err(E_FAULT);
        }
        let n = ((PAGE - at % PAGE) as usize).min(len - done);
        // SAFETY: `pa` is a user frame of this process, reachable through the identity
        // map; `buf` has `len` bytes by the callers below.
        unsafe {
            let user = pa as usize as *mut u8;
            if to_user {
                core::ptr::copy_nonoverlapping(buf.add(done), user, n);
            } else {
                core::ptr::copy_nonoverlapping(user, buf.add(done), n);
            }
        }
        done += n;
    }
    Ok(())
}
pub fn copy_in(va: u64, out: &mut [u8]) -> Result<(), isize> {
    copy(va, out.as_mut_ptr(), out.len(), false)
}
pub fn copy_out(va: u64, data: &[u8]) -> Result<(), isize> {
    copy(va, data.as_ptr() as *mut u8, data.len(), true)
}
/// Fail early, so that a system call with side effects never faults half way.
pub fn check_writable(va: u64, len: usize) -> Result<(), isize> {
    let p = current().ok_or(E_FAULT)?;
    let end = va.checked_add(len as u64).ok_or(E_FAULT)?;
    let mut at = va;
    while at < end {
        match arch::translate_user(p.root, at) {
            Some((_, true)) => at = (at & !(PAGE - 1)) + PAGE,
            _ => return Err(E_FAULT),
        }
    }
    Ok(())
}
