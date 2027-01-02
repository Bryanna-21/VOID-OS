//! Turns a program stored on the filesystem into a running process.
use crate::apps;
use crate::arch;
use crate::fs::storage;
use crate::mm::vmm;
use crate::sched::{self, Process};
use alloc::vec::Vec;
use nebula_core::cap::Cap;
use nebula_core::elf;
use nebula_core::error::{KernelError, Result};
use nebula_core::frame::PAGE;
use nebula_core::package::{HEADER, MAGIC};
use nebula_core::pt::Kind;

const USTACK_PAGES: u64 = 16;
const MAX_PROGRAM: u64 = 1 << 20;
const MAX_FILE: u64 = MAX_PROGRAM + HEADER as u64;

/// Map the program's segments and its stack into `p`; returns the entry address.
fn load(p: &mut Process, image: &[u8]) -> Result<u64> {
    let elf = elf::parse(
        image,
        arch::ELF_CLASS64,
        arch::ELF_MACHINE,
        arch::USER_BASE,
        arch::USER_HEAP,
    )
    .map_err(|_| KernelError::NotExecutable)?;
    for s in &elf.segments[..elf.count] {
        let kind = match (s.exec, s.write) {
            (true, _) => Kind::UserText,
            (false, true) => Kind::UserData,
            (false, false) => Kind::UserRodata,
        };
        let mut va = s.vaddr & !(PAGE - 1);
        while va < s.vaddr + s.mem_size {
            let pa = vmm::map_page(p, va, kind)?;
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
        vmm::map_page(p, arch::USER_END - i * PAGE, Kind::UserData)?;
    }
    Ok(elf.entry)
}

/// Start the program stored as `name`; `give` becomes its handle 0. Returns the pid.
/// Requires the kernel lock (or single-CPU boot).
pub fn spawn_program(name: &[u8], arg: usize, give: Option<Cap>, prio: u8) -> Result<usize> {
    let fs = storage::fs();
    let file = fs.lookup(name)?;
    let size = fs.size(file)?;
    if size == 0 || size > MAX_FILE {
        return Err(KernelError::NotExecutable);
    }
    let mut image = Vec::new();
    image
        .try_reserve_exact(size as usize)
        .map_err(|_| KernelError::NoMemory)?;
    image.resize(size as usize, 0);
    fs.read(file, 0, &mut image)?;

    // A package is checked again every time it starts, and goes by its own name.
    let manifest = if image.starts_with(&MAGIC) {
        Some(apps::verify(&image)?)
    } else {
        None
    };
    let (name, program) = match &manifest {
        Some(m) => (m.name().as_bytes(), &image[HEADER..]),
        None => (name, &image[..]),
    };

    let root = arch::new_space().ok_or(KernelError::NoMemory)?;
    let mut p = Process::new(root);
    let short = name.rsplit(|&b| b == b'/').next().unwrap_or(name);
    let len = short.len().min(p.name.len());
    p.name[..len].copy_from_slice(&short[..len]);
    let started = load(&mut p, program).and_then(|entry| {
        let (id, frame) = sched::new_thread(prio, 0xff).ok_or(KernelError::NoMemory)?;
        Ok((entry, id, frame))
    });
    match started {
        Ok((entry, id, frame)) => sched::start_process(p, id, frame, entry, arg, give),
        Err(e) => {
            arch::destroy_space(root);
            Err(e)
        }
    }
}
