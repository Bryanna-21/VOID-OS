//! Threads and processes. Everything here requires the kernel lock. The scheduling
//! policy itself is `task.rs`, which is portable and lives in the library.
pub mod cpu;
pub mod sync;

use crate::arch::{self, Frame};
use alloc::boxed::Box;
use nebula_core::abi::{PROCESS_NAME, SYS_EXIT};
use nebula_core::cap::{Cap, Table};
use nebula_core::error::Result;
use nebula_core::ipc::Endpoints;
use nebula_core::sched::{MAX_THREADS, Scheduler, State};

pub struct Process {
    pub pid: usize,
    pub parent: usize,
    /// Physical address of the top-level page table.
    pub root: u64,
    pub caps: Table,
    pub pages: usize,
    /// Next address handed out by SYS_MAP.
    pub next: u64,
    /// Set by `kill`: the process ends before it runs again.
    pub doomed: bool,
    /// The program's file name, for the process list.
    pub name: [u8; PROCESS_NAME],
}

impl Process {
    /// A process with an empty address space `root`, a child of the current one.
    pub fn new(root: u64) -> Box<Process> {
        Box::new(Process {
            pid: 0,
            parent: current().map_or(0, |c| c.pid),
            root,
            caps: Table::new(),
            pages: 0,
            next: arch::USER_HEAP,
            doomed: false,
            name: [0; PROCESS_NAME],
        })
    }
}

static mut SCHED: Scheduler = Scheduler::new();
static mut ENDPOINTS: Endpoints = Endpoints::new();
static mut PROCS: [Option<Box<Process>>; MAX_THREADS] = [const { None }; MAX_THREADS];
/// (pid, parent pid, status) of recently finished processes.
static mut EXITS: [(usize, usize, usize); MAX_THREADS] = [(0, 0, 0); MAX_THREADS];
static mut EXIT_AT: usize = 0;
static mut SEQUENCE: usize = 0;

pub fn scheduler() -> &'static mut Scheduler {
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
    scheduler().current[arch::cpu()]
}
pub fn current() -> Option<&'static mut Process> {
    slot(current_id()).as_deref_mut()
}

extern "C" fn thread_exit() -> ! {
    loop {
        arch::syscall(SYS_EXIT, 0);
    }
}

/// Reserve a thread slot with a mapped, guarded kernel stack. Returns the slot and the
/// place for its initial frame. The thread cannot run until it has been started.
pub fn new_thread(prio: u8, affinity: u8) -> Option<(usize, usize)> {
    let id = scheduler().spawn(0, prio, affinity)?;
    scheduler().threads[id].state = State::Free;
    Some((id, cpu::prepare_stack(id)?))
}

fn start(id: usize, frame: usize) {
    scheduler().threads[id].sp = frame;
    scheduler().threads[id].state = State::Ready;
}

pub fn spawn_kernel(
    entry: extern "C" fn(usize),
    arg: usize,
    prio: u8,
    affinity: u8,
) -> Option<usize> {
    let (id, frame) = new_thread(prio, affinity)?;
    // SAFETY: the frame is inside the new thread's stack.
    unsafe {
        (*(frame as *mut Frame)).init(
            entry as *const () as usize,
            arg,
            thread_exit as *const () as usize,
            None,
        )
    };
    start(id, frame);
    Some(id)
}

/// Make a loaded process runnable in thread slot `id`. Returns its pid.
pub fn start_process(
    mut p: Box<Process>,
    id: usize,
    frame: usize,
    entry: u64,
    arg: usize,
    give: Option<Cap>,
) -> Result<usize> {
    if let Some(c) = give {
        // The table of a new process is empty, so this cannot fail.
        p.caps.insert(c)?;
        endpoints().retain(&c);
    }
    // SAFETY: serialised by the kernel lock; the frame is on the new thread's stack.
    unsafe {
        SEQUENCE = (SEQUENCE + 1) & 0xf_ffff;
        p.pid = SEQUENCE << 8 | id;
        (*(frame as *mut Frame)).init(entry as usize, arg, 0, Some(arch::USER_END));
    }
    let pid = p.pid;
    *slot(id) = Some(p);
    start(id, frame);
    Ok(pid)
}

/// End the current thread. A process's memory and handles are released at once.
pub fn exit(status: usize) {
    let id = current_id();
    if let Some(p) = slot(id).take() {
        for c in p.caps.iter() {
            endpoints().release(c);
        }
        crate::net::release(p.pid);
        // Leave the address space before freeing it.
        arch::activate(0);
        cpu::forget_space(arch::cpu());
        arch::destroy_space(p.root);
        // SAFETY: serialised by the kernel lock.
        unsafe {
            EXITS[EXIT_AT % MAX_THREADS] = (p.pid, p.parent, status);
            EXIT_AT += 1;
        }
    }
    scheduler().exit_current(arch::cpu());
    scheduler().wake_blocked();
}

/// Mark `pid`, a child of `caller`, and everything it started, to be ended. Returns false
/// if there is no such child running.
///
/// A thread is never torn down from outside: it may be running on another CPU. Instead
/// the trap handler ends it before it next returns to user space, which for a running
/// thread is at most one timer tick away.
pub fn kill(pid: usize, caller: usize) -> bool {
    let id = pid & 0xff;
    let child = id < MAX_THREADS
        && slot(id)
            .as_ref()
            .is_some_and(|p| p.pid == pid && p.parent == caller && caller != 0);
    if !child {
        return false;
    }
    doom(id);
    // Each pass finds the children of those already marked.
    let mut again = true;
    while again {
        again = false;
        for other in 0..MAX_THREADS {
            let Some((parent, false)) = slot(other).as_ref().map(|p| (p.parent, p.doomed)) else {
                continue;
            };
            let parent_doomed = slot(parent & 0xff)
                .as_ref()
                .is_some_and(|p| p.pid == parent && p.doomed);
            if parent_doomed {
                doom(other);
                again = true;
            }
        }
    }
    true
}

fn doom(id: usize) {
    if let Some(p) = slot(id) {
        p.doomed = true;
    }
    // A sleeping or waiting thread has to run to meet its end.
    let t = &mut scheduler().threads[id];
    if matches!(t.state, State::Sleeping(_) | State::Blocked) {
        t.state = State::Ready;
    }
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
