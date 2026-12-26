//! The root filesystem: on a virtio disk if there is one, otherwise in RAM.
use crate::drivers::virtio_blk::VirtioBlk;
use crate::mm as memory;
use nebula_core::bootfmt::{self, Control, Sectors};
use nebula_core::error::KernelError;
use nebula_core::fdt::BootInfo;
use nebula_core::frame::PAGE;
use nebula_core::fs::{BLOCK, Disk, Fs, FsError};

const RAM_DISK: u64 = 4 << 20;

pub enum Media {
    Virtio(VirtioBlk),
    Ram(&'static mut [[u8; BLOCK]]),
}

impl Disk for Media {
    fn blocks(&self) -> u32 {
        match self {
            Media::Virtio(v) => v.sectors.min(1 << 22) as u32,
            Media::Ram(r) => r.len() as u32,
        }
    }
    fn read(&mut self, n: u32, buf: &mut [u8; BLOCK]) -> Result<(), FsError> {
        match self {
            Media::Virtio(v) => v.transfer(n as u64, buf, false).then_some(()),
            Media::Ram(r) => r.get(n as usize).map(|b| *buf = *b),
        }
        .ok_or(FsError::Io)
    }
    fn write(&mut self, n: u32, buf: &[u8; BLOCK]) -> Result<(), FsError> {
        match self {
            Media::Virtio(v) => {
                let mut copy = *buf;
                v.transfer(n as u64, &mut copy, true).then_some(())
            }
            Media::Ram(r) => r.get_mut(n as usize).map(|b| *b = *buf),
        }
        .ok_or(FsError::Io)
    }
}

static mut FS: Option<Fs<Media>> = None;

/// Requires the kernel lock (or single-CPU boot).
pub fn fs() -> &'static mut Fs<Media> {
    // SAFETY: serialised by the caller as documented.
    unsafe { (*(&raw mut FS)).as_mut().expect("filesystem") }
}

fn ram_disk() -> Option<Media> {
    let p = memory::frames().alloc_contig((RAM_DISK / PAGE) as usize)?;
    // SAFETY: frames owned by the RAM disk for ever, zeroed before use.
    unsafe {
        core::ptr::write_bytes(p as usize as *mut u8, 0, RAM_DISK as usize);
        Some(Media::Ram(core::slice::from_raw_parts_mut(
            p as usize as *mut [u8; BLOCK],
            RAM_DISK as usize / BLOCK,
        )))
    }
}

/// The disk the bootloader started us from, if any.
static mut BOOT: Option<VirtioBlk> = None;

impl Sectors for VirtioBlk {
    fn read(&mut self, n: u64, buf: &mut [u8; BLOCK]) -> bool {
        self.transfer(n, buf, false)
    }
    fn write(&mut self, n: u64, buf: &[u8; BLOCK]) -> bool {
        let mut copy = *buf;
        self.transfer(n, &mut copy, true)
    }
}

/// Tell the bootloader that the slot it last tried works.
pub fn mark_boot_ok() {
    // SAFETY: single-CPU boot.
    if let Some(d) = unsafe { (*(&raw mut BOOT)).as_mut() }
        && let Some(mut c) = Control::load(d)
    {
        let slot = c.last as usize;
        if c.mark_successful() && c.store(d) {
            kprintln!("boot: slot {} marked good", bootfmt::slot_name(slot));
        }
    }
}

/// Sort the virtio disks into the boot disk and the first other one.
fn find_disks(info: &BootInfo) -> Result<Option<VirtioBlk>, KernelError> {
    let full = KernelError::Device("out of memory");
    let mut page = memory::zeroed_frame().ok_or(full)?;
    let mut root = None;
    for &a in &info.virtio[..info.virtio_count] {
        if a >= crate::arch::RAM_BASE {
            continue;
        }
        let Some(mut d) = VirtioBlk::probe(a, page) else {
            continue;
        };
        let mut first = [0u8; BLOCK];
        let is_boot = d.transfer(0, &mut first, false) && bootfmt::is_boot_disk(&first);
        // SAFETY: single-CPU boot.
        let boot = unsafe { &mut *(&raw mut BOOT) };
        if is_boot && boot.is_none() {
            *boot = Some(d);
        } else if !is_boot && root.is_none() {
            root = Some(d);
        } else {
            d.reset();
            continue;
        }
        // The device keeps its queue page; the next one needs another.
        page = memory::zeroed_frame().ok_or(full)?;
    }
    Ok(root)
}

/// A blank disk is formatted; a disk holding anything else is left untouched.
pub fn init(info: &BootInfo) -> Result<&'static str, KernelError> {
    let no_ram = KernelError::Device("no memory for a RAM disk");
    let disk = find_disks(info)?;
    let (media, what) = match disk {
        Some(v) => (Media::Virtio(v), "virtio disk"),
        None => (ram_disk().ok_or(no_ram)?, "RAM disk"),
    };
    let (fs, what) = match Fs::mount(media) {
        Ok(f) => (f, what),
        Err((FsError::NotFormatted, mut m)) => {
            let mut first = [0u8; BLOCK];
            if m.read(0, &mut first).is_err() || first.iter().any(|&b| b != 0) {
                kprintln!("storage: disk holds unknown data, not formatting it");
                m = ram_disk().ok_or(no_ram)?;
            }
            (
                Fs::format(m, 128).map_err(|_| KernelError::Device("format failed"))?,
                what,
            )
        }
        Err(_) => return Err(KernelError::Device("filesystem is damaged")),
    };
    // SAFETY: single-CPU boot.
    unsafe { *(&raw mut FS) = Some(fs) };
    Ok(what)
}
