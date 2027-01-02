//! One function per system call. See `abi.rs` for the arguments of each.
use super::Out;
use crate::apps;
use crate::arch;
use crate::console;
use crate::drivers::display;
use crate::drivers::rtc;
use crate::fs::storage;
use crate::loader;
use crate::mm::{self, vmm};
use crate::modem;
use crate::poweroff;
use crate::sched::{self, Process, Wait, cpu};
use crate::screenlock;
use crate::ship;
use alloc::vec;
use core::sync::atomic::{AtomicI32, AtomicU32, Ordering::SeqCst};
use nebula_core::abi::*;
use nebula_core::cap::{Cap, Object};
use nebula_core::error::{KernelError, Result};
use nebula_core::frame::PAGE;
use nebula_core::ipc::Message;
use nebula_core::pt::Kind;
use nebula_core::sched::{MAX_THREADS, State};
use nebula_fs::File;

type Args = [usize; 5];

fn value(v: usize) -> Result<Out> {
    Ok(Out::Value(v))
}

fn process() -> Result<&'static mut Process> {
    sched::current().ok_or(KernelError::Invalid)
}

/// The capability behind handle `h`, which must carry `rights`.
fn cap(h: usize, rights: u32) -> Result<Cap> {
    process()?.caps.get(h, rights)
}

fn filesystem(h: usize, rights: u32) -> Result<Cap> {
    let c = cap(h, rights)?;
    match c.object {
        Object::Fs => Ok(c),
        _ => Err(KernelError::BadHandle),
    }
}

fn file_of(c: Cap) -> Result<File> {
    match c.object {
        Object::File { inode, generation } => Ok(File {
            index: inode,
            generation,
        }),
        _ => Err(KernelError::BadHandle),
    }
}

fn display_of(h: usize, rights: u32) -> Result<()> {
    match cap(h, rights)?.object {
        Object::Display => Ok(()),
        _ => Err(KernelError::BadHandle),
    }
}

fn endpoint(h: usize, rights: u32) -> Result<u16> {
    match cap(h, rights)?.object {
        Object::Endpoint(e) => Ok(e),
        _ => Err(KernelError::BadHandle),
    }
}

fn name_arg(ptr: usize, len: usize, buf: &mut [u8; NAME_MAX]) -> Result<&[u8]> {
    if len == 0 || len > NAME_MAX {
        return Err(KernelError::Invalid);
    }
    vmm::copy_in(ptr as u64, &mut buf[..len])?;
    Ok(&buf[..len])
}

/// A name that is about to be written, removed or created.
fn changeable(name: &[u8]) -> Result<&[u8]> {
    if name.starts_with(SYSTEM_DIR) {
        return Err(KernelError::Permission);
    }
    Ok(name)
}

// ---- scheduling -------------------------------------------------------------------
pub fn sys_yield(_: Args) -> Result<Out> {
    Ok(Out::Yield)
}

pub fn sys_sleep(a: Args) -> Result<Out> {
    Ok(Out::Sleep(a[0] as u64))
}

pub fn sys_exit(a: Args) -> Result<Out> {
    Ok(Out::Exit(a[0] & (STATUS_FAULT - 1)))
}

pub fn sys_ticks(_: Args) -> Result<Out> {
    value((sched::scheduler().now & isize::MAX as u64) as usize)
}

pub fn sys_info(a: Args) -> Result<Out> {
    value(match a[0] {
        INFO_PID => sched::current().map_or(0, |p| p.pid),
        INFO_CPU => arch::cpu(),
        INFO_NCPU => cpu::cpus_online(),
        INFO_FREE_PAGES => mm::frames().free_frames(),
        INFO_RAM_MIB => crate::ram_mib(),
        INFO_SIGNED_APPS => usize::from(apps::checks_signatures()),
        _ => return Err(KernelError::Invalid),
    })
}

// ---- console ----------------------------------------------------------------------
pub fn sys_write(a: Args) -> Result<Out> {
    let mut buf = [0u8; 256];
    if a[1] == 0 || a[1] > MAX_IO {
        return Err(KernelError::Invalid);
    }
    let mut done = 0;
    while done < a[1] {
        let len = (a[1] - done).min(buf.len());
        let at = (a[0] as u64)
            .checked_add(done as u64)
            .ok_or(KernelError::Fault)?;
        vmm::copy_in(at, &mut buf[..len])?;
        console::write_user(&buf[..len]);
        done += len;
    }
    value(a[1])
}

pub fn sys_console_read(a: Args) -> Result<Out> {
    let len = a[1].min(64);
    vmm::check_writable(a[0] as u64, len)?;
    let mut buf = [0u8; 64];
    let mut got = 0;
    while got < len {
        let Some(b) = console::uart_get() else { break };
        buf[got] = b;
        got += 1;
    }
    vmm::copy_out(a[0] as u64, &buf[..got])?;
    value(got)
}

// ---- processes and memory ---------------------------------------------------------
pub fn sys_spawn(a: Args) -> Result<Out> {
    filesystem(a[0], RIGHT_READ)?;
    let mut namebuf = [0u8; NAME_MAX];
    let name = name_arg(a[1], a[2], &mut namebuf)?;
    let (give, mask) = (a[3] & 0xffff, (a[3] >> 16) as u32);
    let give = if give == NO_HANDLE {
        None
    } else {
        Some(process()?.caps.delegate(give, mask)?)
    };
    value(loader::spawn_program(name, a[4], give, 5)?)
}

pub fn sys_wait(a: Args) -> Result<Out> {
    let me = process()?.pid;
    match sched::wait(a[0], me) {
        Wait::Done(s) => value(s),
        Wait::Running if a[1] & WAIT_NOW != 0 => Err(KernelError::Again),
        Wait::Running => Ok(Out::Block),
        Wait::Unknown => Err(KernelError::NotFound),
    }
}

pub fn sys_kill(a: Args) -> Result<Out> {
    let me = process()?.pid;
    if sched::kill(a[0], me) {
        value(0)
    } else {
        Err(KernelError::NotFound)
    }
}

// ---- time -------------------------------------------------------------------------
/// How the time is shown, set by the launcher from the saved settings.
static ZONE: AtomicI32 = AtomicI32::new(0);
static HOURS: AtomicU32 = AtomicU32::new(24);

pub fn sys_time(a: Args) -> Result<Out> {
    let words = [rtc::now(), ZONE.load(SeqCst) as u32, HOURS.load(SeqCst)];
    let mut bytes = [0u8; 12];
    for (i, w) in words.iter().enumerate() {
        bytes[i * 4..i * 4 + 4].copy_from_slice(&w.to_le_bytes());
    }
    vmm::copy_out(a[0] as u64, &bytes)?;
    value(0)
}

pub fn sys_set_clock(a: Args) -> Result<Out> {
    display_of(a[0], RIGHT_CONTROL)?;
    let (zone, hours) = (a[1] as i32, a[2]);
    if !(ZONE_MIN..=ZONE_MAX).contains(&zone) || !(hours == 12 || hours == 24) {
        return Err(KernelError::Invalid);
    }
    ZONE.store(zone, SeqCst);
    rtc::set_shift(a[3] as i32);
    HOURS.store(hours as u32, SeqCst);
    value(0)
}

// ---- the system -------------------------------------------------------------------
pub fn sys_process(a: Args) -> Result<Out> {
    cap(a[0], RIGHT_SYSTEM)?;
    let (id, p) = (0..MAX_THREADS)
        .filter_map(|id| sched::slot(id).as_deref().map(|p| (id, p)))
        .nth(a[1])
        .ok_or(KernelError::NotFound)?;
    let thread = &sched::scheduler().threads[id];
    let state = match thread.state {
        State::Running => PROCESS_RUNNING,
        State::Ready => PROCESS_READY,
        _ => PROCESS_WAITING,
    };
    let words = [
        p.pid as u32,
        p.parent as u32,
        p.pages as u32,
        thread.ran_ticks.min(u64::from(u32::MAX)) as u32,
        state,
    ];
    let mut out = [0u8; PROCESS_BYTES];
    for (i, w) in words.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&w.to_le_bytes());
    }
    out[20..].copy_from_slice(&p.name);
    vmm::copy_out(a[2] as u64, &out)?;
    value(0)
}

pub fn sys_power(a: Args) -> Result<Out> {
    cap(a[0], RIGHT_SYSTEM)?;
    if a[1] != POWER_OFF && a[1] != POWER_RESTART {
        return Err(KernelError::Invalid);
    }
    storage::fs().flush()?;
    if a[1] == POWER_OFF {
        kprintln!("power: off");
        poweroff()
    }
    kprintln!("power: restarting");
    crate::restart()
}

pub fn sys_install(a: Args) -> Result<Out> {
    cap(a[0], RIGHT_SYSTEM)?;
    let mut namebuf = [0u8; NAME_MAX];
    apps::install(name_arg(a[1], a[2], &mut namebuf)?)?;
    value(0)
}

pub fn sys_uninstall(a: Args) -> Result<Out> {
    cap(a[0], RIGHT_SYSTEM)?;
    let mut namebuf = [0u8; NAME_MAX];
    apps::uninstall(name_arg(a[1], a[2], &mut namebuf)?)?;
    value(0)
}

pub fn sys_guard(a: Args) -> Result<Out> {
    cap(a[0], RIGHT_SYSTEM)?;
    let mut namebuf = [0u8; NAME_MAX];
    let name = name_arg(a[2], a[3], &mut namebuf)?;
    apps::guard(a[1], name)?;
    value(0)
}

pub fn sys_lock(a: Args) -> Result<Out> {
    let c = cap(a[0], RIGHT_LOCK)?;
    let now = sched::scheduler().now;
    // Room for "old\nnew".
    let mut buf = [0u8; 2 * PIN_MAX + 1];
    let len = a[3];
    if matches!(a[1], LOCK_CHECK | LOCK_SET) {
        if len == 0 || len > buf.len() {
            return Err(KernelError::Invalid);
        }
        vmm::copy_in(a[2] as u64, &mut buf[..len])?;
    }
    let text = &buf[..len.min(buf.len())];
    match a[1] {
        LOCK_STATUS => return value(usize::from(screenlock::is_set()?)),
        LOCK_WAIT => return value(screenlock::wait(now)? as usize),
        LOCK_CHECK => screenlock::check(text, now)?,
        LOCK_SET => {
            let at = text
                .iter()
                .position(|&b| b == b'\n')
                .ok_or(KernelError::Invalid)?;
            screenlock::set(&text[..at], &text[at + 1..], now)?;
        }
        LOCK_RESET if c.object == Object::Fs => screenlock::reset()?,
        LOCK_RESET => return Err(KernelError::Permission),
        _ => return Err(KernelError::Invalid),
    }
    value(0)
}

pub fn sys_ship(a: Args) -> Result<Out> {
    let c = cap(a[0], RIGHT_LOCK)?;
    match a[1] {
        SHIP_ERASE => {
            // The console already has the machine in its hands; a screen must know the PIN.
            if c.object != Object::Fs && screenlock::is_set()? {
                let mut pin = [0u8; PIN_MAX];
                if a[3] == 0 || a[3] > PIN_MAX {
                    return Err(KernelError::Permission);
                }
                vmm::copy_in(a[2] as u64, &mut pin[..a[3]])?;
                screenlock::check(&pin[..a[3]], sched::scheduler().now)?;
            }
            ship::request_erase()?;
            kprintln!("erase: asked for, restarting");
            crate::restart()
        }
        SHIP_UPDATE => value(ship::update()?),
        _ => Err(KernelError::Invalid),
    }
}

pub fn sys_modem(a: Args) -> Result<Out> {
    cap(a[0], RIGHT_PHONE)?;
    if a[1] == MODEM_PRESENT {
        return value(usize::from(modem::channel().is_some()));
    }
    let channel = modem::channel().ok_or(KernelError::NotFound)?;
    let mut buf = [0u8; MODEM_MAX];
    let len = a[3].min(MODEM_MAX);
    match a[1] {
        MODEM_READ => {
            // Checked before anything is taken from the modem.
            vmm::check_writable(a[2] as u64, len)?;
            let got = channel.read(&mut buf[..len]);
            vmm::copy_out(a[2] as u64, &buf[..got])?;
            value(got)
        }
        MODEM_WRITE => {
            if a[3] == 0 || a[3] > MODEM_MAX {
                return Err(KernelError::Invalid);
            }
            vmm::copy_in(a[2] as u64, &mut buf[..len])?;
            if !channel.write(&buf[..len]) {
                return Err(KernelError::Io);
            }
            value(len)
        }
        _ => Err(KernelError::Invalid),
    }
}

pub fn sys_map(a: Args) -> Result<Out> {
    let p = process()?;
    let pages = a[0] as u64;
    let start = p.next;
    let limit = arch::USER_END - 64 * PAGE;
    if pages == 0 || pages > (limit - start) / PAGE {
        return Err(KernelError::NoMemory);
    }
    for i in 0..pages {
        // Pages mapped before a failure stay with the process until it exits.
        vmm::map_page(p, start + i * PAGE, Kind::UserData)?;
        p.next += PAGE;
    }
    value(start as usize)
}

// ---- messages and handles ---------------------------------------------------------
pub fn sys_ep_create(_: Args) -> Result<Out> {
    let caps = &mut process()?.caps;
    let e = sched::endpoints().create()?;
    let cap = Cap {
        object: Object::Endpoint(e),
        rights: RIGHT_READ | RIGHT_WRITE | RIGHT_GRANT,
        offset: 0,
    };
    let h = caps
        .insert(cap)
        .inspect_err(|_| sched::endpoints().release(&cap))?;
    value(h)
}

pub fn sys_send(a: Args) -> Result<Out> {
    let e = endpoint(a[0], RIGHT_WRITE)?;
    let mut data = [0u8; MSG_BYTES];
    vmm::copy_in(a[1] as u64, &mut data)?;
    let cap = if a[2] == NO_HANDLE {
        None
    } else {
        Some(process()?.caps.delegate(a[2], a[3] as u32)?)
    };
    if let Some(c) = cap {
        sched::endpoints().retain(&c);
    }
    match sched::endpoints().send(e, Message { data, cap }) {
        Ok(()) => {
            sched::scheduler().wake_blocked();
            value(0)
        }
        Err(_) => {
            if let Some(c) = cap {
                sched::endpoints().release(&c);
            }
            // A full queue that only the sender holds can never drain.
            if sched::endpoints().refs(e) <= 1 {
                Err(KernelError::Peer)
            } else {
                Ok(Out::Block)
            }
        }
    }
}

pub fn sys_recv(a: Args) -> Result<Out> {
    let e = endpoint(a[0], RIGHT_READ)?;
    vmm::check_writable(a[1] as u64, MSG_BYTES)?;
    let Some(m) = sched::endpoints().peek(e) else {
        return if sched::endpoints().refs(e) <= 1 {
            Err(KernelError::Peer)
        } else {
            Ok(Out::Block)
        };
    };
    // Take the message only once its capability has somewhere to go.
    let h = match m.cap {
        Some(c) => process()?.caps.insert(c)?,
        None => NO_HANDLE,
    };
    sched::endpoints().recv(e)?;
    vmm::copy_out(a[1] as u64, &m.data)?;
    sched::scheduler().wake_blocked();
    value(h)
}

pub fn sys_close(a: Args) -> Result<Out> {
    let c = process()?.caps.remove(a[0])?;
    sched::endpoints().release(&c);
    sched::scheduler().wake_blocked();
    value(0)
}

// ---- files ------------------------------------------------------------------------
pub fn sys_open(a: Args) -> Result<Out> {
    let flags = a[3];
    let write = flags & (OPEN_CREATE | OPEN_WRITE | OPEN_TRUNC) != 0;
    let root = filesystem(a[0], RIGHT_READ | if write { RIGHT_WRITE } else { 0 })?;
    let mut namebuf = [0u8; NAME_MAX];
    let mut name = name_arg(a[1], a[2], &mut namebuf)?;
    if write {
        name = changeable(name)?;
    }
    // The PIN's record, and the copy it is first written to, are the kernel's alone.
    if name.starts_with(LOCK_FILE) {
        return Err(KernelError::Permission);
    }
    let fs = storage::fs();
    let file = if flags & OPEN_CREATE != 0 {
        fs.create(name)
    } else {
        fs.lookup(name)
    }?;
    if flags & OPEN_TRUNC != 0 {
        fs.truncate(file)?;
    }
    let writable = if flags & OPEN_WRITE != 0 {
        RIGHT_WRITE
    } else {
        0
    };
    value(process()?.caps.insert(Cap {
        object: Object::File {
            inode: file.index,
            generation: file.generation,
        },
        rights: RIGHT_READ | writable | (root.rights & RIGHT_GRANT),
        offset: 0,
    })?)
}

/// Move the file position of handle `h` on by `done` bytes.
fn advance(h: usize, done: usize) -> Result<Out> {
    if let Some(c) = process()?.caps.get_mut(h) {
        c.offset += done as u64;
    }
    value(done)
}

pub fn sys_read(a: Args) -> Result<Out> {
    let c = cap(a[0], RIGHT_READ)?;
    let file = file_of(c)?;
    let len = a[2].min(MAX_IO);
    vmm::check_writable(a[1] as u64, len)?;
    let mut buf = vec![0u8; len];
    let got = storage::fs().read(file, c.offset, &mut buf)?;
    vmm::copy_out(a[1] as u64, &buf[..got])?;
    advance(a[0], got)
}

pub fn sys_fwrite(a: Args) -> Result<Out> {
    let c = cap(a[0], RIGHT_WRITE)?;
    let file = file_of(c)?;
    let mut buf = vec![0u8; a[2].min(MAX_IO)];
    vmm::copy_in(a[1] as u64, &mut buf)?;
    let done = storage::fs().write(file, c.offset, &buf)?;
    advance(a[0], done)
}

pub fn sys_seek(a: Args) -> Result<Out> {
    file_of(cap(a[0], 0)?)?;
    process()?
        .caps
        .get_mut(a[0])
        .ok_or(KernelError::BadHandle)?
        .offset = a[1] as u64;
    value(0)
}

pub fn sys_remove(a: Args) -> Result<Out> {
    filesystem(a[0], RIGHT_WRITE)?;
    let mut namebuf = [0u8; NAME_MAX];
    let name = changeable(name_arg(a[1], a[2], &mut namebuf)?)?;
    storage::fs().remove(name)?;
    value(0)
}

pub fn sys_mkdir(a: Args) -> Result<Out> {
    filesystem(a[0], RIGHT_WRITE)?;
    let mut namebuf = [0u8; NAME_MAX];
    let name = changeable(name_arg(a[1], a[2], &mut namebuf)?)?;
    storage::fs().mkdir(name)?;
    value(0)
}

pub fn sys_rename(a: Args) -> Result<Out> {
    filesystem(a[0], RIGHT_WRITE)?;
    let (mut from, mut to) = ([0u8; NAME_MAX], [0u8; NAME_MAX]);
    let from = changeable(name_arg(a[1], a[2], &mut from)?)?;
    let to = changeable(name_arg(a[3], a[4], &mut to)?)?;
    storage::fs().rename(from, to)?;
    value(0)
}

pub fn sys_list(a: Args) -> Result<Out> {
    filesystem(a[0], RIGHT_READ)?;
    let mut name = [0u8; NAME_MAX];
    vmm::check_writable(a[2] as u64, NAME_MAX)?;
    let len = storage::fs().list(a[1], &mut name)?;
    vmm::copy_out(a[2] as u64, &name[..len])?;
    value(len)
}

// ---- display ----------------------------------------------------------------------
pub fn sys_screen(a: Args) -> Result<Out> {
    display_of(a[0], 0)?;
    value(display::size().ok_or(KernelError::Invalid)?)
}

pub fn sys_blit(a: Args) -> Result<Out> {
    display_of(a[0], RIGHT_WRITE)?;
    let pair = |v: usize| ((v >> 16) as u32 & 0xffff, v as u32 & 0xffff);
    let ((x, y), (w, h)) = (pair(a[2]), pair(a[3]));
    display::blit(a[1] as u64, x, y, w, h)?;
    value(0)
}

pub fn sys_touch(a: Args) -> Result<Out> {
    display_of(a[0], RIGHT_READ)?;
    value(display::touch(sched::scheduler().now).map_or(0, |t| t.pack()))
}

pub fn sys_held(a: Args) -> Result<Out> {
    display_of(a[0], RIGHT_CONTROL)?;
    let pair = |v: usize| ((v >> 16) as u32 & 0xffff, v as u32 & 0xffff);
    let ((x, y), (w, h)) = (pair(a[1]), pair(a[2]));
    let held = display::held((x, y, w, h), sched::scheduler().now);
    value(held.min(i32::MAX as u64) as usize)
}
