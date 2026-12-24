//! System calls. Runs in trap context with the kernel lock held.
use crate::arch::{self, Frame};
use crate::{display, kernel, memory, process, storage, sync, virt};
use alloc::vec;
use nebula_core::abi::*;
use nebula_core::cap::{Cap, Object};
use nebula_core::frame::PAGE;
use nebula_core::fs::{File, FsError};
use nebula_core::ipc::Message;
use nebula_core::pt::Kind;

enum Out {
    Value(isize),
    /// Put the thread to sleep on an event and run the system call again when woken.
    Block,
}

fn fs_error(e: FsError) -> isize {
    match e {
        FsError::NotFound => E_NOENT,
        FsError::NoSpace | FsError::TooBig => E_NOSPC,
        FsError::BadName => E_INVAL,
        _ => E_IO,
    }
}

pub fn dispatch(f: *mut Frame, fr: &mut Frame, from_user: bool) -> *mut Frame {
    let (n, a) = fr.syscall_args();
    let cpu = arch::cpu();
    let s = process::sched();
    match n {
        SYS_YIELD => kernel::reschedule(f),
        SYS_SLEEP => {
            fr.set_ret(0);
            s.sleep_current(cpu, a[0] as u64);
            kernel::reschedule(f)
        }
        SYS_EXIT => {
            process::exit(a[0] & (STATUS_FAULT - 1));
            kernel::reschedule(f)
        }
        SYS_TICKS => {
            fr.set_ret((s.now & isize::MAX as u64) as isize);
            f
        }
        SYS_INFO => {
            fr.set_ret(info(a[0]));
            f
        }
        // Everything else acts on a process's own memory and handles.
        _ if !from_user => {
            fr.set_ret(E_INVAL);
            f
        }
        _ => match user_call(n, a) {
            Ok(Out::Value(v)) => {
                fr.set_ret(v);
                f
            }
            Ok(Out::Block) => {
                fr.restart_syscall();
                s.block_current(cpu);
                kernel::reschedule(f)
            }
            Err(e) => {
                fr.set_ret(e);
                f
            }
        },
    }
}

fn info(what: usize) -> isize {
    (match what {
        INFO_PID => process::current().map_or(0, |p| p.pid),
        INFO_CPU => arch::cpu(),
        INFO_NCPU => kernel::cpus_online(),
        INFO_FREE_PAGES => memory::frames().free_frames(),
        INFO_RAM_MIB => kernel::ram_mib(),
        _ => return E_INVAL,
    }) as isize
}

fn name_arg(ptr: usize, len: usize, buf: &mut [u8; NAME_MAX]) -> Result<&[u8], isize> {
    if len == 0 || len > NAME_MAX {
        return Err(E_INVAL);
    }
    process::copy_in(ptr as u64, &mut buf[..len])?;
    Ok(&buf[..len])
}

fn file_of(c: Cap) -> Result<File, isize> {
    match c.object {
        Object::File { inode, generation } => Ok(File { inode, generation }),
        _ => Err(E_BADH),
    }
}

fn display_of(c: Cap) -> Result<(), isize> {
    match c.object {
        Object::Display => Ok(()),
        _ => Err(E_BADH),
    }
}

fn endpoint_of(c: Cap) -> Result<u16, isize> {
    match c.object {
        Object::Endpoint(e) => Ok(e),
        _ => Err(E_BADH),
    }
}

fn user_call(n: usize, a: [usize; 5]) -> Result<Out, isize> {
    let value = |v: usize| Ok(Out::Value(v as isize));
    let caps = &mut process::current().ok_or(E_INVAL)?.caps;
    let need_fs = |h: usize, rights: u32| -> Result<Cap, isize> {
        let c = process::current().ok_or(E_INVAL)?.caps.get(h, rights)?;
        if c.object == Object::Fs {
            Ok(c)
        } else {
            Err(E_BADH)
        }
    };
    let mut namebuf = [0u8; NAME_MAX];
    match n {
        SYS_WRITE => {
            let mut buf = [0u8; 256];
            if a[1] == 0 || a[1] > MAX_IO {
                return Err(E_INVAL);
            }
            let mut done = 0;
            while done < a[1] {
                let len = (a[1] - done).min(buf.len());
                let at = (a[0] as u64).checked_add(done as u64).ok_or(E_FAULT)?;
                process::copy_in(at, &mut buf[..len])?;
                sync::with_console(|| {
                    for &b in &buf[..len] {
                        if b == b'\n' {
                            virt::uart_put(b'\r');
                        }
                        // No control sequences from user programs.
                        let ok = b == b'\n' || (0x20..0x7f).contains(&b);
                        virt::uart_put(if ok { b } else { b'?' });
                    }
                });
                done += len;
            }
            value(a[1])
        }
        SYS_SCREEN => {
            display_of(caps.get(a[0], 0)?)?;
            display::size().ok_or(E_INVAL).and_then(value)
        }
        SYS_BLIT => {
            display_of(caps.get(a[0], RIGHT_WRITE)?)?;
            let pair = |v: usize| ((v >> 16) as u32 & 0xffff, v as u32 & 0xffff);
            let ((x, y), (w, h)) = (pair(a[2]), pair(a[3]));
            display::blit(a[1] as u64, x, y, w, h)?;
            value(0)
        }
        SYS_TOUCH => {
            display_of(caps.get(a[0], RIGHT_READ)?)?;
            value(display::touch().map_or(0, |t| t.pack()))
        }
        SYS_CONSOLE_READ => {
            let len = a[1].min(64);
            process::check_writable(a[0] as u64, len)?;
            let mut buf = [0u8; 64];
            let mut got = 0;
            while got < len {
                let Some(b) = virt::uart_get() else { break };
                buf[got] = b;
                got += 1;
            }
            process::copy_out(a[0] as u64, &buf[..got])?;
            value(got)
        }
        SYS_MAP => {
            let p = process::current().ok_or(E_INVAL)?;
            let pages = a[0] as u64;
            let start = p.next;
            let limit = arch::USER_END - 64 * PAGE;
            if pages == 0 || pages > (limit - start) / PAGE {
                return Err(E_NOMEM);
            }
            for i in 0..pages {
                // Pages mapped before a failure stay with the process until it exits.
                process::map_page(p, start + i * PAGE, Kind::UserData)?;
                p.next += PAGE;
            }
            value(start as usize)
        }
        SYS_EP_CREATE => {
            let e = process::endpoints().create()?;
            let cap = Cap {
                object: Object::Endpoint(e),
                rights: RIGHT_READ | RIGHT_WRITE | RIGHT_GRANT,
                offset: 0,
            };
            caps.insert(cap)
                .inspect_err(|_| process::endpoints().release(&cap))
                .and_then(value)
        }
        SYS_SEND => {
            let e = endpoint_of(caps.get(a[0], RIGHT_WRITE)?)?;
            let mut data = [0u8; MSG_BYTES];
            process::copy_in(a[1] as u64, &mut data)?;
            let cap = if a[2] == NO_HANDLE {
                None
            } else {
                Some(caps.delegate(a[2], a[3] as u32)?)
            };
            if let Some(c) = cap {
                process::endpoints().retain(&c);
            }
            match process::endpoints().send(e, Message { data, cap }) {
                Ok(()) => {
                    process::sched().wake_blocked();
                    value(0)
                }
                Err(_) => {
                    if let Some(c) = cap {
                        process::endpoints().release(&c);
                    }
                    // A full queue that only the sender holds can never drain.
                    if process::endpoints().refs(e) <= 1 {
                        Err(E_PEER)
                    } else {
                        Ok(Out::Block)
                    }
                }
            }
        }
        SYS_RECV => {
            let e = endpoint_of(caps.get(a[0], RIGHT_READ)?)?;
            process::check_writable(a[1] as u64, MSG_BYTES)?;
            let Some(m) = process::endpoints().peek(e) else {
                return if process::endpoints().refs(e) <= 1 {
                    Err(E_PEER)
                } else {
                    Ok(Out::Block)
                };
            };
            // Take the message only once its capability has somewhere to go.
            let h = match m.cap {
                Some(c) => caps.insert(c)?,
                None => NO_HANDLE,
            };
            process::endpoints().recv(e)?;
            process::copy_out(a[1] as u64, &m.data)?;
            process::sched().wake_blocked();
            value(h)
        }
        SYS_CLOSE => {
            let c = caps.remove(a[0])?;
            process::endpoints().release(&c);
            process::sched().wake_blocked();
            value(0)
        }
        SYS_SPAWN => {
            need_fs(a[0], RIGHT_READ)?;
            let name = name_arg(a[1], a[2], &mut namebuf)?;
            let (give, mask) = (a[3] & 0xffff, (a[3] >> 16) as u32);
            let give = if give == NO_HANDLE {
                None
            } else {
                Some(caps.delegate(give, mask)?)
            };
            process::spawn_program(name, a[4], give, 5).and_then(value)
        }
        SYS_WAIT => {
            let me = process::current().ok_or(E_INVAL)?.pid;
            match process::wait(a[0], me) {
                process::Wait::Done(s) => value(s),
                process::Wait::Running => Ok(Out::Block),
                process::Wait::Unknown => Err(E_NOENT),
            }
        }
        SYS_OPEN => {
            let flags = a[3];
            let write = flags & (OPEN_CREATE | OPEN_WRITE | OPEN_TRUNC) != 0;
            let root = need_fs(a[0], RIGHT_READ | if write { RIGHT_WRITE } else { 0 })?;
            let name = name_arg(a[1], a[2], &mut namebuf)?;
            let fs = storage::fs();
            let file = if flags & OPEN_CREATE != 0 {
                fs.create(name)
            } else {
                fs.lookup(name)
            }
            .map_err(fs_error)?;
            if flags & OPEN_TRUNC != 0 {
                fs.truncate(file).map_err(fs_error)?;
            }
            let writable = if flags & OPEN_WRITE != 0 {
                RIGHT_WRITE
            } else {
                0
            };
            caps.insert(Cap {
                object: Object::File {
                    inode: file.inode,
                    generation: file.generation,
                },
                rights: RIGHT_READ | writable | (root.rights & RIGHT_GRANT),
                offset: 0,
            })
            .and_then(value)
        }
        SYS_READ | SYS_FWRITE => {
            let writing = n == SYS_FWRITE;
            let c = caps.get(a[0], if writing { RIGHT_WRITE } else { RIGHT_READ })?;
            let file = file_of(c)?;
            let len = a[2].min(MAX_IO);
            let mut buf = vec![0u8; len];
            let done = if writing {
                process::copy_in(a[1] as u64, &mut buf)?;
                storage::fs()
                    .write(file, c.offset, &buf)
                    .map_err(fs_error)?
            } else {
                process::check_writable(a[1] as u64, len)?;
                let got = storage::fs()
                    .read(file, c.offset, &mut buf)
                    .map_err(fs_error)?;
                process::copy_out(a[1] as u64, &buf[..got])?;
                got
            };
            if let Some(c) = caps.get_mut(a[0]) {
                c.offset += done as u64;
            }
            value(done)
        }
        SYS_SEEK => {
            file_of(caps.get(a[0], 0)?)?;
            caps.get_mut(a[0]).ok_or(E_BADH)?.offset = a[1] as u64;
            value(0)
        }
        SYS_REMOVE => {
            need_fs(a[0], RIGHT_WRITE)?;
            let name = name_arg(a[1], a[2], &mut namebuf)?;
            storage::fs().remove(name).map_err(fs_error)?;
            value(0)
        }
        SYS_LIST => {
            need_fs(a[0], RIGHT_READ)?;
            let mut name = [0u8; NAME_MAX];
            process::check_writable(a[2] as u64, NAME_MAX)?;
            let len = storage::fs().list(a[1], &mut name).map_err(fs_error)?;
            process::copy_out(a[2] as u64, &name[..len])?;
            value(len)
        }
        _ => Err(E_INVAL),
    }
}
