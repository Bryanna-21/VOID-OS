//! The filesystems. The root is NebFS, on a virtio disk if one holds it or is blank,
//! otherwise in RAM. FAT32 and ext2 disks appear under `mnt/diskN/`. Only virtio disks
//! are ever formatted; SD cards and UFS are used as they are.
use crate::drivers::rtc;
use crate::drivers::virtio_blk::VirtioBlk;
use crate::mm as memory;
use alloc::boxed::Box;
use alloc::format;
use alloc::vec::Vec;
use nebula_core::bootfmt::{self, Control, Sectors};
use nebula_core::error::KernelError;
use nebula_core::fdt::BootInfo;
use nebula_core::frame::PAGE;
use nebula_drivers::storage::{
    BlockDevice, BlockError, Partition, SECTOR as BLOCK, Shared, partitions,
};
use nebula_fs::cache::Cache;
use nebula_fs::ext2::{self, Ext2};
use nebula_fs::fat32::{self, Fat32};
use nebula_fs::{FileSystem, Vfs, nebfs};

const RAM_DISK: u64 = 4 << 20;
/// Sectors cached per disk (64 KiB).
const CACHE: usize = 128;
/// Data disks looked at.
const MAX_DISKS: usize = 8;
/// Volumes mounted under `mnt/`; each costs a cache.
const MAX_VOLUMES: u32 = 8;

pub enum Media {
    Virtio(VirtioBlk),
    Pci(Box<dyn BlockDevice>),
    Ram(&'static mut [[u8; BLOCK]]),
}

impl BlockDevice for Media {
    fn flush(&mut self) -> Result<(), BlockError> {
        match self {
            Media::Pci(d) => d.flush(),
            _ => Ok(()),
        }
    }
    fn sectors(&self) -> u64 {
        match self {
            Media::Virtio(v) => v.sectors,
            Media::Pci(d) => d.sectors(),
            Media::Ram(r) => r.len() as u64,
        }
    }
    fn read(&mut self, n: u64, buf: &mut [u8; BLOCK]) -> Result<(), BlockError> {
        match self {
            Media::Pci(d) => return d.read(n, buf),
            Media::Virtio(v) => v.transfer(n, buf, false).then_some(()),
            Media::Ram(r) => r.get(n as usize).map(|b| *buf = *b),
        }
        .ok_or(BlockError::Io)
    }
    fn write(&mut self, n: u64, buf: &[u8; BLOCK]) -> Result<(), BlockError> {
        match self {
            Media::Pci(d) => return d.write(n, buf),
            Media::Virtio(v) => {
                let mut copy = *buf;
                v.transfer(n, &mut copy, true).then_some(())
            }
            Media::Ram(r) => r.get_mut(n as usize).map(|b| *b = *buf),
        }
        .ok_or(BlockError::Io)
    }
}

static mut FS: Option<Vfs> = None;

/// Requires the kernel lock (or single-CPU boot).
pub fn fs() -> &'static mut Vfs {
    // Whatever is changed now is dated now.
    nebula_fs::set_now(rtc::now());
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

/// The boot disk, if there is one. Requires the kernel lock.
pub fn boot_disk() -> Option<&'static mut VirtioBlk> {
    // SAFETY: serialised by the caller as documented.
    unsafe { (*(&raw mut BOOT)).as_mut() }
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

/// Sort the virtio disks into the boot disk and the others.
fn find_disks(info: &BootInfo) -> Result<Vec<VirtioBlk>, KernelError> {
    let full = KernelError::Device("out of memory");
    let mut page = memory::zeroed_frame().ok_or(full)?;
    let mut data = Vec::new();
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
        } else if !is_boot && data.len() < MAX_DISKS {
            data.push(d);
        } else {
            d.reset();
            continue;
        }
        // The device keeps its queue page; the next one needs another.
        page = memory::zeroed_frame().ok_or(full)?;
    }
    Ok(data)
}

/// What a disk or partition holds, judged from its first sectors.
#[derive(Clone, Copy)]
enum Kind {
    Nebfs,
    Ext2,
    Fat32,
    Unknown,
}

fn identify(d: &mut impl BlockDevice) -> Kind {
    let mut first = [0u8; BLOCK];
    let mut third = [0u8; BLOCK];
    if d.read(0, &mut first).is_err() || d.read(2, &mut third).is_err() {
        return Kind::Unknown;
    }
    if nebfs::is_nebfs(&first) {
        Kind::Nebfs
    } else if fat32::is_fat32(&first) {
        Kind::Fat32
    } else if ext2::is_ext2(&third) {
        Kind::Ext2
    } else {
        Kind::Unknown
    }
}

/// Whether the first 68 KiB are zero. Many formats leave sector 0 empty (ext2 starts at
/// byte 1024, others at 64 KiB), so one empty sector does not make a disk blank.
fn blank(d: &mut impl BlockDevice) -> bool {
    let mut b = [0u8; BLOCK];
    (0..136.min(d.sectors())).all(|n| d.read(n, &mut b).is_ok() && b.iter().all(|&x| x == 0))
}

/// Mount a volume under the next free `mnt/diskN/`. Returns false if `device` holds
/// no filesystem that is known.
fn mount_volume<D: BlockDevice + 'static>(vfs: &mut Vfs, mut device: D, count: &mut u32) -> bool {
    let kind = identify(&mut device);
    if matches!(kind, Kind::Unknown) || *count >= MAX_VOLUMES {
        return false;
    }
    let device = Cache::new(device, CACHE);
    let (fs, what): (Box<dyn FileSystem>, &str) = match kind {
        Kind::Nebfs => match nebfs::Fs::mount(device) {
            Ok(f) => (Box::new(f), "NebFS"),
            Err((e, _)) => {
                kprintln!("storage: NebFS volume not mounted: {e:?}");
                return true;
            }
        },
        Kind::Fat32 => match Fat32::mount(device) {
            Ok(f) => (Box::new(f), "FAT32"),
            Err((e, _)) => {
                kprintln!("storage: FAT32 volume not mounted: {e:?}");
                return true;
            }
        },
        _ => match Ext2::mount(device) {
            Ok(f) => {
                let what = if f.read_only {
                    "ext2, read-only"
                } else {
                    "ext2"
                };
                (Box::new(f), what)
            }
            Err((e, _)) => {
                kprintln!("storage: ext2/3/4 volume not mounted: {e:?}");
                return true;
            }
        },
    };
    let name = format!("disk{}", *count + 1);
    if vfs.mount(&name, fs).is_ok() {
        *count += 1;
        kprintln!("storage: {what} volume at mnt/{name}/");
    }
    true
}

/// Mount the volumes of a data disk: the whole disk, or each of its partitions.
fn mount_disk(vfs: &mut Vfs, disk: Media, count: &mut u32) {
    let mut disk = Shared::new(disk);
    if mount_volume(vfs, disk.clone(), count) {
        return;
    }
    let mut mounted = false;
    for (start, length) in partitions(&mut disk) {
        let part = Partition {
            device: disk.clone(),
            start,
            length,
        };
        mounted |= mount_volume(vfs, part, count);
    }
    if !mounted {
        kprintln!("storage: a disk holds unknown data and is left untouched");
    }
}

/// A blank disk may be formatted; a disk holding anything else is never written unless
/// its format is one of those understood.
pub fn init(info: &BootInfo) -> Result<&'static str, KernelError> {
    let no_ram = KernelError::Device("no memory for a RAM disk");
    let failed = KernelError::Device("format failed");
    let mut disks = find_disks(info)?;
    let mut media: Vec<Media> = Vec::new();
    for d in disks.drain(..) {
        media.push(Media::Virtio(d));
    }
    media.extend(crate::drivers::pci::disks(info).into_iter().map(Media::Pci));
    // The root: an existing NebFS disk, else the first blank one, else memory.
    let existing = media
        .iter_mut()
        .position(|m| matches!(identify(m), Kind::Nebfs));
    let chosen = existing.or_else(|| {
        media
            .iter_mut()
            .position(|m| matches!(m, Media::Virtio(_)) && blank(m))
    });
    let (root, fresh, what) = match chosen {
        Some(i) => {
            let what = match media[i] {
                Media::Pci(_) => "disk on the PCI bus",
                _ => "virtio disk",
            };
            (media.remove(i), existing.is_none(), what)
        }
        None => (ram_disk().ok_or(no_ram)?, true, "RAM disk"),
    };
    let root = Cache::new(root, CACHE);
    let root = if fresh {
        nebfs::Fs::format(root, 128).map_err(|_| failed)?
    } else {
        nebfs::Fs::mount(root).map_err(|_| KernelError::Device("filesystem is damaged"))?
    };
    let mut vfs = Vfs::new(Box::new(root));
    let mut count = 0;
    for m in media {
        mount_disk(&mut vfs, m, &mut count);
    }
    // SAFETY: single-CPU boot.
    unsafe { *(&raw mut FS) = Some(vfs) };
    Ok(what)
}
