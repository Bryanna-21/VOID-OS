use core::alloc::Layout;
use nebula_core::abi::*;
use nebula_core::bootfmt::*;
use nebula_core::cap::{self, Cap, Object, Table};
use nebula_core::edit;
use nebula_core::elf::{self, ElfError};
use nebula_core::fdt::{self, FdtError, GicKind, PsciConduit};
use nebula_core::frame::{FrameAlloc, FrameError, PAGE};
use nebula_core::fs::{BLOCK, Disk, Fs, FsError};
use nebula_core::gfx::Rect;
use nebula_core::heap::Heap;
use nebula_core::ipc::{self, Endpoints, Message};
use nebula_core::pt::{self, Kind};
use nebula_core::sched::MAX_THREADS;
use nebula_core::sched::{MAX_CPUS, Scheduler, State};
use nebula_core::sha256;

const A: &[u8] = include_bytes!("virt-gicv2.dtb");
const B: &[u8] = include_bytes!("virt-gicv2-1g-4cpu.dtb");
const C: &[u8] = include_bytes!("virt-gicv3.dtb");

#[test]
fn fdt_real_qemu_gicv2_128m() {
    let i = fdt::parse(A).unwrap();
    assert_eq!(
        (i.mem_base, i.mem_size, i.cpus),
        (0x4000_0000, 128 << 20, 1)
    );
    assert_eq!(
        i.gic,
        GicKind::V2 {
            dist: 0x0800_0000,
            cpu: 0x0801_0000
        }
    );
    assert_ne!(i.psci, PsciConduit::Absent);
    assert_eq!(i.uart, Some(0x0900_0000));
    assert_eq!(i.virtio_count, 32);
}

#[test]
fn fdt_real_qemu_1g_4cpu() {
    let i = fdt::parse(B).unwrap();
    assert_eq!((i.mem_size, i.cpus), (1 << 30, 4));
}

#[test]
fn fdt_gicv3_is_detected_not_misused() {
    assert_eq!(
        fdt::parse(C).unwrap().gic,
        GicKind::V3 {
            dist: 0x0800_0000,
            redist: 0x080a_0000
        }
    );
}

#[test]
fn fdt_rejects_garbage_and_every_truncation() {
    assert_eq!(fdt::parse(&[]), Err(FdtError::TooSmall));
    let mut bad = A.to_vec();
    bad[0] ^= 1;
    assert_eq!(fdt::parse(&bad), Err(FdtError::BadMagic));
    for n in 0..A.len() {
        // Must never panic; anything shorter than totalsize must be an error.
        assert!(fdt::parse(&A[..n]).is_err(), "truncation at {n} accepted");
    }
}

#[test]
fn fdt_fuzz_bitflips_never_panic() {
    let mut x = 0x1234_5678_9abc_def0u64;
    for _ in 0..20000 {
        let mut d = A.to_vec();
        for _ in 0..4 {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            let i = (x as usize) % d.len();
            d[i] ^= 1 << ((x >> 40) & 7);
        }
        let _ = fdt::parse(&d);
    }
}

#[test]
fn frames_alloc_free_reuse_and_double_free() {
    let mut bits = [0u64; 4];
    let mut f = FrameAlloc::new(&mut bits, 0x4000_0000, 100).unwrap();
    assert_eq!(f.free_frames(), 100);
    let a = f.alloc().unwrap();
    let b = f.alloc_contig(4).unwrap();
    assert_eq!(a, 0x4000_0000);
    assert_eq!(b, 0x4000_0000 + PAGE);
    assert_eq!(f.free_frames(), 95);
    f.free_contig(b, 4).unwrap();
    assert_eq!(f.free_contig(b, 4), Err(FrameError::DoubleFree));
    assert_eq!(f.free_contig(a + 1, 1), Err(FrameError::Unaligned));
    assert_eq!(f.free_contig(0x3000_0000, 1), Err(FrameError::OutOfRange));
    assert_eq!(f.free_frames(), 99);
}

#[test]
fn frames_exhaustion_and_padding_bits_never_handed_out() {
    let mut bits = [0u64; 2];
    let mut f = FrameAlloc::new(&mut bits, 0x8000_0000, 70).unwrap();
    let mut got = vec![];
    while let Some(p) = f.alloc() {
        got.push(p);
    }
    assert_eq!(got.len(), 70);
    assert!(got.iter().all(|&p| p < 0x8000_0000 + 70 * PAGE));
    assert_eq!(f.alloc_contig(1), None);
    assert!(FrameAlloc::new(&mut bits[..1], 0, 70).is_err());
}

#[test]
fn frames_contiguous_respects_fragmentation() {
    let mut bits = [0u64; 1];
    let mut f = FrameAlloc::new(&mut bits, 0, 8).unwrap();
    let p: Vec<_> = (0..8).map(|_| f.alloc().unwrap()).collect();
    for i in [1usize, 3, 5] {
        f.free_contig(p[i], 1).unwrap();
    }
    assert_eq!(f.alloc_contig(2), None); // 3 free frames, none adjacent
    f.free_contig(p[2], 1).unwrap();
    assert_eq!(f.alloc_contig(3), Some(p[1]));
}

#[test]
fn frames_reserve_marks_range() {
    let mut bits = [0u64; 1];
    let mut f = FrameAlloc::new(&mut bits, 0x1000, 16).unwrap();
    f.reserve(0x2000, 0x2000);
    assert_eq!(f.free_frames(), 14);
    f.reserve(0x2000, 0x2000); // idempotent
    assert_eq!(f.free_frames(), 14);
    assert_eq!(f.alloc(), Some(0x1000));
    assert_eq!(f.alloc(), Some(0x4000));
}

#[test]
fn pt_never_write_and_execute() {
    for k in [Kind::Text, Kind::Rodata, Kind::Data, Kind::Device] {
        assert!(!pt::is_wx(pt::page_desc(0x4008_0000, k)), "{k:?}");
        assert!(!pt::is_wx(pt::block_desc(0x4000_0000, k)), "{k:?}");
        assert_ne!(pt::attrs(k) & pt::UXN, 0);
    }
    assert_eq!(pt::attrs(Kind::Text) & pt::PXN, 0); // text executes
    assert_ne!(pt::attrs(Kind::Data) & pt::PXN, 0);
    assert_eq!(
        pt::page_desc(0x4008_1234, Kind::Data) & pt::ADDR_MASK,
        0x4008_1000
    );
    assert_eq!(pt::table_desc(0x4010_0000) & 3, 3);
}

fn mk(s: &mut Scheduler, sp: usize, p: u8) -> usize {
    s.spawn(sp, p, 0xff).unwrap()
}

#[test]
fn sched_round_robin_same_priority() {
    let mut s = Scheduler::new();
    let (a, b, c) = (mk(&mut s, 0xa, 5), mk(&mut s, 0xb, 5), mk(&mut s, 0xc, 5));
    let mut order = vec![];
    let mut sp = 0usize;
    for _ in 0..6 {
        sp = s.switch(0, sp);
        order.push(s.current[0]);
    }
    assert_eq!(order, [a, b, c, a, b, c]);
}

#[test]
fn sched_priority_sleep_block_and_idle() {
    let mut s = Scheduler::new();
    let lo = mk(&mut s, 1, 2);
    let hi = mk(&mut s, 2, 9);
    s.switch(0, 0);
    assert_eq!(s.current[0], hi);
    s.sleep_current(0, 3);
    s.switch(0, 0);
    assert_eq!(s.current[0], lo);
    s.block_current(0);
    s.switch(0, 0);
    assert_eq!(s.current[0], 0, "idle");
    s.wake_blocked();
    s.switch(0, 0);
    assert_eq!(s.current[0], lo);
    for _ in 0..3 {
        s.tick(0);
    }
    s.switch(0, 0);
    assert_eq!(s.current[0], hi);
    s.exit_current(0);
    s.switch(0, 0);
    assert_eq!(s.current[0], lo);
}

#[test]
fn sched_cpus_never_share_a_thread_and_respect_affinity() {
    let mut s = Scheduler::new();
    let a = mk(&mut s, 0xa, 5);
    let pinned = s.spawn(0xb, 9, 1 << 1).unwrap();
    s.switch(0, 0);
    assert_eq!(s.current[0], a, "pinned thread must not run on CPU 0");
    s.switch(1, 0);
    assert_eq!(s.current[1], pinned);
    s.switch(2, 0);
    assert_eq!(s.current[2], 2, "nothing left: idle");
    s.tick(1);
    assert_eq!(s.now, 0, "only CPU 0 keeps time");
}

#[test]
fn sched_slots_are_bounded_and_reused() {
    let mut s = Scheduler::new();
    let ids: Vec<_> = (MAX_CPUS..MAX_THREADS).map(|_| mk(&mut s, 1, 1)).collect();
    assert!(s.spawn(1, 1, 1).is_none());
    s.switch(0, 0);
    assert_eq!(s.threads[s.current[0]].state, State::Running);
    let dead = s.current[0];
    s.exit_current(0);
    assert_eq!(mk(&mut s, 2, 1), dead);
    assert_eq!(ids.len(), 56);
}

#[test]
fn heap_alloc_align_coalesce_exhaust() {
    let mut mem = vec![0u8; 1 << 16];
    let mut h = Heap::empty();
    // SAFETY: the vector outlives the heap and is not otherwise touched.
    unsafe { h.init(mem.as_mut_ptr(), mem.len()) };
    let all = h.free_bytes();
    let mut x = 0x9e37_79b9u64;
    let mut live: Vec<(*mut u8, Layout, u8)> = vec![];
    for i in 0..20000u32 {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        if !x.is_multiple_of(3) || live.is_empty() {
            let l =
                Layout::from_size_align(1 + (x >> 8) as usize % 700, 1 << ((x >> 32) % 9)).unwrap();
            let p = h.alloc(l);
            if !p.is_null() {
                assert_eq!(p as usize % l.align(), 0);
                let tag = i as u8;
                // SAFETY: freshly allocated block of l.size() bytes.
                unsafe { p.write_bytes(tag, l.size()) };
                live.push((p, l, tag));
            }
        } else {
            let (p, l, tag) = live.swap_remove((x >> 16) as usize % live.len());
            // SAFETY: p is live and was filled with `tag`; then freed exactly once.
            unsafe {
                assert!(
                    std::slice::from_raw_parts(p, l.size())
                        .iter()
                        .all(|&b| b == tag)
                );
                h.dealloc(p, l);
            }
        }
    }
    for (p, l, _) in live {
        // SAFETY: still live.
        unsafe { h.dealloc(p, l) };
    }
    assert_eq!(h.free_bytes(), all, "everything coalesced back");
    assert!(!h.alloc(Layout::from_size_align(all, 8).unwrap()).is_null());
    assert!(h.alloc(Layout::from_size_align(8, 8).unwrap()).is_null());
}

fn elf64(vaddr: u64, flags: u32, entry: u64) -> Vec<u8> {
    let mut b = vec![0u8; 256];
    b[..6].copy_from_slice(b"\x7fELF\x02\x01");
    let mut put = |o: usize, v: u64, n: usize| b[o..o + n].copy_from_slice(&v.to_le_bytes()[..n]);
    put(16, 2, 2);
    put(18, 183, 2);
    put(24, entry, 8);
    put(32, 64, 8);
    put(54, 56, 2);
    put(56, 1, 2);
    put(64, 1, 4);
    put(68, flags as u64, 4);
    put(72, 128, 8);
    put(80, vaddr, 8);
    put(96, 16, 8);
    put(104, 32, 8);
    b
}

#[test]
fn elf_accepts_valid_and_rejects_hostile() {
    let p = |b: &[u8]| elf::parse(b, true, 183, 0x1000, 0x10000).map(|i| i.count);
    assert_eq!(p(&elf64(0x2000, 5, 0x2000)), Ok(1));
    assert_eq!(p(&elf64(0x2000, 7, 0x2000)), Err(ElfError::BadSegment)); // W+X
    assert_eq!(p(&elf64(0x20000, 5, 0x20000)), Err(ElfError::BadSegment)); // outside
    assert_eq!(p(&elf64(u64::MAX - 4, 5, 0)), Err(ElfError::BadSegment)); // overflow
    assert_eq!(p(&elf64(0x2000, 5, 0x3000)), Err(ElfError::BadEntry));
    assert_eq!(p(b"nope"), Err(ElfError::BadMagic));
    let good = elf64(0x2000, 5, 0x2000);
    for n in 0..144 {
        assert!(p(&good[..n]).is_err(), "truncation {n}");
    }
    for i in 0..good.len() * 8 {
        let mut d = good.clone();
        d[i / 8] ^= 1 << (i % 8);
        let _ = p(&d);
    }
}

#[test]
fn capabilities_only_lose_rights() {
    let mut t = Table::new();
    let h = t
        .insert(Cap {
            object: Object::Fs,
            rights: RIGHT_READ | RIGHT_GRANT,
            offset: 0,
        })
        .unwrap();
    assert_eq!(t.get(h, RIGHT_WRITE), Err(E_PERM));
    assert_eq!(t.delegate(h, !0).unwrap().rights, RIGHT_READ | RIGHT_GRANT);
    let weak = t.delegate(h, RIGHT_READ).unwrap();
    let w = t.insert(weak).unwrap();
    assert_eq!(t.delegate(w, !0), Err(E_PERM), "no GRANT, cannot pass on");
    assert_eq!(t.get(99, 0), Err(E_BADH));
    t.remove(h).unwrap();
    assert_eq!(t.remove(h), Err(E_BADH));
    while t.insert(weak).is_ok() {}
    assert_eq!(t.iter().count(), cap::MAX_HANDLES);
}

#[test]
fn ipc_queue_order_bounds_and_lifetime() {
    let mut e = Endpoints::new();
    let a = e.create().unwrap();
    let b = e.create().unwrap();
    let msg = |n: u8| Message {
        data: [n; MSG_BYTES],
        cap: None,
    };
    for i in 0..ipc::DEPTH as u8 {
        e.send(a, msg(i)).unwrap();
    }
    assert_eq!(e.send(a, msg(9)), Err(E_AGAIN));
    assert_eq!(e.recv(a).unwrap().data[0], 0);
    e.send(a, msg(4)).unwrap();
    for i in 1..=ipc::DEPTH as u8 {
        assert_eq!(e.recv(a).unwrap().data[0], i);
    }
    assert_eq!(e.recv(a).err(), Some(E_AGAIN));
    // A capability queued in a destroyed endpoint is released with it.
    let cb = Cap {
        object: Object::Endpoint(b),
        rights: RIGHT_WRITE,
        offset: 0,
    };
    e.retain(&cb);
    e.send(
        a,
        Message {
            data: [0; MSG_BYTES],
            cap: Some(cb),
        },
    )
    .unwrap();
    assert_eq!(e.refs(b), 2);
    e.release(&Cap {
        object: Object::Endpoint(a),
        rights: 0,
        offset: 0,
    });
    assert_eq!((e.refs(a), e.refs(b)), (0, 1));
}

struct Mem(Vec<[u8; BLOCK]>, usize);
impl Disk for Mem {
    fn blocks(&self) -> u32 {
        self.0.len() as u32
    }
    fn read(&mut self, n: u32, b: &mut [u8; BLOCK]) -> Result<(), FsError> {
        *b = *self.0.get(n as usize).ok_or(FsError::Io)?;
        Ok(())
    }
    fn write(&mut self, n: u32, b: &[u8; BLOCK]) -> Result<(), FsError> {
        self.1 = self.1.checked_sub(1).ok_or(FsError::Io)?; // injected power cut
        *self.0.get_mut(n as usize).ok_or(FsError::Io)? = *b;
        Ok(())
    }
}
fn disk(n: usize) -> Mem {
    Mem(vec![[0; BLOCK]; n], usize::MAX)
}

#[test]
fn fs_create_write_read_persist_remove() {
    let mut f = Fs::format(disk(40000), 64).unwrap();
    let free = f.free_blocks().unwrap();
    let big: Vec<u8> = (0..300_000u32).map(|i| (i * 7 % 251) as u8).collect();
    let a = f.create(b"sys/a").unwrap();
    f.write(a, 0, &big).unwrap(); // direct, indirect and double indirect
    let b = f.create(b"b").unwrap();
    f.write(b, 5000, b"sparse").unwrap();
    let mut f = Fs::mount(f.disk).map_err(|e| e.0).unwrap();
    let mut out = vec![0; big.len() + 10];
    let a = f.lookup(b"sys/a").unwrap();
    assert_eq!(f.read(a, 0, &mut out).unwrap(), big.len());
    assert_eq!(&out[..big.len()], &big[..]);
    let b = f.lookup(b"b").unwrap();
    assert_eq!(f.size(b).unwrap(), 5006);
    assert_eq!(f.read(b, 4998, &mut out).unwrap(), 8);
    assert_eq!(&out[..8], b"\0\0sparse");
    let mut name = [0; NAME_MAX];
    assert_eq!(f.list(1, &mut name), Ok(1));
    assert_eq!(f.list(2, &mut name), Err(FsError::NotFound));
    f.remove(b"sys/a").unwrap();
    f.remove(b"b").unwrap();
    assert_eq!(f.free_blocks().unwrap(), free, "no blocks leaked");
    assert_eq!(f.size(a), Err(FsError::NotFound), "stale handle refused");
    let c = f.create(b"c").unwrap();
    assert_ne!(c, a);
}

#[test]
fn fs_full_disk_bad_input_and_power_cut() {
    let mut f = Fs::format(disk(64), 8).unwrap();
    let a = f.create(b"a").unwrap();
    assert_eq!(f.write(a, 0, &[1; 64 * BLOCK]), Err(FsError::NoSpace));
    f.truncate(a).unwrap();
    f.write(a, 0, &[2; 1000]).unwrap();
    assert_eq!(f.create(&[b'x'; NAME_MAX + 1]), Err(FsError::BadName));
    assert_eq!(
        Fs::mount(disk(64)).err().map(|e| e.0),
        Some(FsError::NotFormatted)
    );
    // Cut power after every possible write; two files must never share a block.
    for cut in 0..60 {
        let mut f = Fs::format(disk(64), 8).unwrap();
        f.disk.1 = cut;
        let _ = f.create(b"a").and_then(|a| f.write(a, 0, &[0xaa; 9000]));
        let _ = f.remove(b"a");
        let _ = f.create(b"b").and_then(|b| f.write(b, 0, &[0xbb; 9000]));
        f.disk.1 = usize::MAX;
        let mut f = Fs::mount(f.disk).map_err(|e| e.0).unwrap();
        let Ok(c) = f.create(b"c") else { continue };
        let _ = f.write(c, 0, &[0xcc; 9000]);
        for (name, v) in [(b"a", 0xaa), (b"b", 0xbb)] {
            if let Ok(x) = f.lookup(name) {
                let mut out = [0; 9000];
                let n = f.read(x, 0, &mut out).unwrap();
                assert!(out[..n].iter().all(|&y| y == v || y == 0), "cut {cut}");
            }
        }
    }
}

#[test]
fn frames_aligned_allocation() {
    let mut bits = [0u64; 1];
    let mut f = FrameAlloc::new(&mut bits, 0x1000, 32).unwrap();
    let a = f.alloc_aligned(4).unwrap();
    assert_eq!(a % (4 * PAGE), 0);
    let b = f.alloc_aligned(4).unwrap();
    assert!(b.is_multiple_of(4 * PAGE) && a != b);
    assert_eq!(f.alloc_aligned(3), None);
    f.free_contig(a, 4).unwrap();
}

#[test]
fn fdt_reports_bootargs_cpu_ids_and_reserved() {
    let i = fdt::parse(B).unwrap();
    assert_eq!(&i.cpu_ids[..4], &[0, 1, 2, 3]);
    assert_eq!(i.reserved_count, 0);
}

#[test]
fn user_pages_are_el0_only_where_intended() {
    for k in [Kind::Text, Kind::Rodata, Kind::Data, Kind::Device] {
        assert_eq!(pt::attrs(k) & pt::AP_EL0, 0, "{k:?} must be kernel-only");
        assert_eq!(
            nebula_core::pt32::policy(k).0 & 0b010,
            0,
            "{k:?} must be kernel-only (v7)"
        );
    }
    assert!(!pt::is_wx(pt::page_desc(0, Kind::UserData)));
    assert!(!pt::is_wx(pt::page_desc(0, Kind::UserText)));
    assert_ne!(pt::attrs(Kind::UserText) & pt::PXN, 0);
}

#[test]
fn armv7_descriptors_match_architecture_bits() {
    use nebula_core::pt32::{section, small_page, table};
    assert_eq!(small_page(0x4000_1000, Kind::Data), 0x4000_1000 | 0x45f);
    assert_eq!(small_page(0x4000_1000, Kind::Text), 0x4000_1000 | 0x65e);
    assert_eq!(section(0x4010_0000, Kind::Data), 0x4010_0000 | 0x1_141f);
    assert_eq!(table(0x4002_0400), 0x4002_0401);
    for k in [
        Kind::Text,
        Kind::Rodata,
        Kind::Data,
        Kind::Device,
        Kind::UserText,
        Kind::UserData,
    ] {
        let (ap, xn, _) = nebula_core::pt32::policy(k);
        assert!(ap & 0b100 != 0 || xn, "{k:?} is writable and executable");
    }
}

#[test]
fn sha256_known_answers() {
    let hex = |d: &[u8]| {
        sha256::digest(d)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    };
    assert_eq!(
        hex(b""),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(
        hex(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(
        hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
        "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
    );
    assert_eq!(
        hex(&[b'a'; 1_000_000]),
        "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
    );
}

struct BootDisk(std::collections::HashMap<u64, [u8; 512]>);
impl Sectors for BootDisk {
    fn read(&mut self, n: u64, b: &mut [u8; 512]) -> bool {
        *b = self.0.get(&n).copied().unwrap_or([0; 512]);
        true
    }
    fn write(&mut self, n: u64, b: &[u8; 512]) -> bool {
        self.0.insert(n, *b);
        true
    }
}

fn slot(priority: u8, tries: u8, successful: bool) -> Slot {
    Slot {
        priority,
        tries,
        successful,
    }
}

#[test]
fn boot_slots_try_then_fall_back() {
    let mut c = Control {
        sequence: 0,
        slots: [slot(1, 0, true), slot(2, 3, false)],
        last: 0,
    };
    for _ in 0..3 {
        assert_eq!(c.choose(), Some(1), "the new slot gets three attempts");
    }
    assert_eq!(c.choose(), Some(0), "then the old good one");
    assert!(!c.mark_successful(), "already good");
    c.disable(0);
    assert_eq!(c.choose(), None);
}

#[test]
fn boot_control_survives_a_torn_write() {
    let mut d = BootDisk(Default::default());
    let mut c = Control {
        sequence: 0,
        slots: [slot(1, 3, false), slot(0, 0, false)],
        last: 0,
    };
    assert!(c.store(&mut d) && c.choose() == Some(0) && c.mark_successful() && c.store(&mut d));
    assert_eq!(Control::load(&mut d), Some(c));
    d.0.get_mut(&(1 + (c.sequence % 2) as u64)).unwrap()[9] ^= 1;
    let old = Control::load(&mut d).unwrap();
    assert_eq!(old.sequence, c.sequence - 1);
}

#[test]
fn boot_image_is_verified() {
    use nebula_core::bootfmt::LoadError::{BadSignature, Damaged};
    let mut d = BootDisk(Default::default());
    let image: Vec<u8> = (0..1500u32).map(|i| i as u8).collect();
    let h = ImageHeader {
        arch: ARCH_AARCH64,
        size: image.len() as u32,
        sha256: sha256::digest(&image),
        signature: [0; 64],
    };
    d.write(slot_start(1), &h.encode());
    for (i, c) in image.chunks(512).enumerate() {
        let mut b = [0; 512];
        b[..c.len()].copy_from_slice(c);
        d.write(slot_start(1) + 1 + i as u64, &b);
    }
    let mut out = vec![0; 4096];
    // An unsigned image is refused as soon as a key is demanded.
    let key = [7; 32];
    assert_eq!(
        load_slot(&mut d, 1, ARCH_AARCH64, Some(&key), &mut out),
        Err(BadSignature)
    );
    assert_eq!(load_slot(&mut d, 1, ARCH_AARCH64, None, &mut out), Ok(1500));
    assert_eq!(&out[..1500], &image[..]);
    assert_eq!(
        load_slot(&mut d, 1, ARCH_ARMV7, None, &mut out),
        Err(Damaged)
    );
    assert_eq!(
        load_slot(&mut d, 0, ARCH_AARCH64, None, &mut out),
        Err(Damaged)
    );
    assert_eq!(
        load_slot(&mut d, 1, ARCH_AARCH64, None, &mut out[..1000]),
        Err(Damaged)
    );
    d.0.get_mut(&(slot_start(1) + 2)).unwrap()[0] ^= 1;
    assert_eq!(
        load_slot(&mut d, 1, ARCH_AARCH64, None, &mut out),
        Err(Damaged)
    );
}

fn unhex(s: &str) -> Vec<u8> {
    if s == "-" {
        return Vec::new();
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

#[test]
fn sha512_matches_reference() {
    for line in include_str!("data/sha512.txt").lines().skip(1) {
        let (n, hex) = line.split_once(' ').unwrap();
        let data: Vec<u8> = (0..n.parse::<usize>().unwrap())
            .map(|i| (i % 251) as u8)
            .collect();
        let want = unhex(hex);
        assert_eq!(nebula_core::sha512::digest(&[&data])[..], want[..], "{n}");
        // Split into uneven parts: the result must not depend on the boundaries.
        let (a, b) = data.split_at(data.len() / 3);
        assert_eq!(nebula_core::sha512::digest(&[a, b])[..], want[..], "{n}");
    }
}

#[test]
fn ed25519_matches_wycheproof_and_openssl() {
    let (mut good, mut bad) = (0, 0);
    for line in include_str!("data/ed25519.txt").lines() {
        if line.starts_with('#') {
            continue;
        }
        let f: Vec<&str> = line.split(' ').collect();
        let (key, msg, sig) = (unhex(f[0]), unhex(f[1]), unhex(f[2]));
        // A signature of the wrong length cannot even be passed in.
        let got = match (<[u8; 32]>::try_from(key), <[u8; 64]>::try_from(sig)) {
            (Ok(k), Ok(s)) => nebula_core::ed25519::verify(&k, &msg, &s),
            _ => false,
        };
        assert_eq!(got, f[3] == "1", "{line}");
        if got { good += 1 } else { bad += 1 }
    }
    assert!(good > 150 && bad > 150, "{good} {bad}");
}

#[test]
fn touches_are_assembled_scaled_and_packed() {
    use nebula_core::touch::{ABS_MAX, Phase, Touch, Tracker};
    let mut t = Tracker::new(480, 800);
    let mut feed = |events: &[(u16, u16, u32)]| {
        events
            .iter()
            .filter_map(|&(k, c, v)| t.event(k, c, v))
            .collect::<Vec<_>>()
    };
    let syn = (0, 0, 0);
    // Moving without pressing is not a touch.
    assert_eq!(feed(&[(3, 0, 100), syn]), []);
    let down = feed(&[(3, 0, ABS_MAX), (3, 1, 0), (1, 0x110, 1), syn]);
    assert_eq!(
        down,
        [Touch {
            phase: Phase::Down,
            x: 479,
            y: 0
        }]
    );
    let moved = feed(&[(3, 1, ABS_MAX + 9), syn]);
    assert_eq!(
        moved,
        [Touch {
            phase: Phase::Move,
            x: 479,
            y: 799
        }]
    );
    assert_eq!(feed(&[syn]), []);
    assert_eq!(feed(&[(1, 0x110, 0), syn])[0].phase, Phase::Up);
    for x in [0, 1279, 0x3fff] {
        for phase in [Phase::Down, Phase::Move, Phase::Up] {
            let touch = Touch { phase, x, y: x };
            assert!(touch.pack() != 0 && touch.pack() <= i32::MAX as usize);
            assert_eq!(Touch::unpack(touch.pack()), Some(touch));
        }
    }
    assert_eq!(Touch::unpack(0), None);
}

#[test]
fn drawing_stays_inside_the_canvas() {
    use nebula_core::gfx::{Canvas, Rect};
    let mut px = vec![0u32; 20 * 10 + 5];
    assert!(Canvas::new(&mut px, 40, 10).is_none());
    let mut c = Canvas::new(&mut px, 20, 10).unwrap();
    c.rect(18, 8, usize::MAX, usize::MAX, 1);
    c.rect(50, 50, 5, 5, 1);
    c.text(16, 6, 3, 1, b"W?");
    let whole = Rect {
        x: 0,
        y: 0,
        w: 100,
        h: 100,
    };
    let changed = c.stroke((0, 0), (19, 9), 9, whole, 2).unwrap();
    assert_eq!(
        changed,
        Rect {
            x: 0,
            y: 0,
            w: 20,
            h: 10
        }
    );
    assert!(px[200..].iter().all(|&p| p == 0), "wrote past the canvas");

    // A clipped stroke leaves everything outside the clip alone.
    let mut px = vec![0u32; 200];
    let mut c = Canvas::new(&mut px, 20, 10).unwrap();
    let clip = Rect {
        x: 5,
        y: 2,
        w: 10,
        h: 6,
    };
    c.stroke((0, 0), (19, 9), 5, clip, 7);
    for (i, &p) in px.iter().enumerate() {
        assert!(p == 0 || clip.contains(i % 20, i / 20));
    }
    assert!(px.contains(&7));
}

#[test]
fn calculator() {
    use nebula_core::calc::Calc;
    let run = |keys: &str| {
        let mut c = Calc::default();
        for k in keys.bytes() {
            c.key(k);
        }
        String::from_utf8(c.show(&mut [0; 16]).to_vec()).unwrap()
    };
    assert_eq!(run(""), "0");
    assert_eq!(run("12*34="), "408");
    assert_eq!(run("2+3*4="), "20"); // left to right, like a pocket calculator
    assert_eq!(run("3-10="), "-7");
    assert_eq!(run("7/2="), "3");
    assert_eq!(run("5+-2="), "3"); // the later operator wins
    assert_eq!(run("8=+2="), "10"); // carry on from a result
    assert_eq!(run("8=5"), "5");
    assert_eq!(run("1/0="), "ERROR");
    assert_eq!(run("1/0=5"), "ERROR");
    assert_eq!(run("1/0=C5"), "5");
    assert_eq!(run("999999999999*2="), "ERROR");
    assert_eq!(run("9999999999999999"), "999999999999");
}

#[test]
fn keyboard_keys_are_distinct_and_stay_inside_their_area() {
    let area = Rect {
        x: 0,
        y: 421,
        w: 480,
        h: 307,
    };
    let keys: Vec<(u8, Rect)> = (0..edit::KEYS).map(|i| edit::key(area, i)).collect();
    for (i, (code, r)) in keys.iter().enumerate() {
        assert!(r.x >= area.x && r.x + r.w <= area.x + area.w, "key {i}");
        assert!(r.y >= area.y && r.y + r.h <= area.y + area.h, "key {i}");
        for (other, o) in &keys[i + 1..] {
            assert!(r.intersect(*o).is_none(), "{code} overlaps {other}");
            assert_ne!(code, other);
        }
    }
    for c in (b'A'..=b'Z').chain(b'0'..=b'9').chain(*b" \n-,.?") {
        assert!(keys.iter().any(|k| k.0 == c), "no key for {c}");
    }
}

#[test]
fn note_edits_stays_in_bounds_and_wraps() {
    let mut note = edit::Note::default();
    note.press(edit::DELETE);
    assert_eq!(note.text(), b"");
    for &k in b"ABCD\nEF" {
        note.press(k);
    }
    note.press(0);
    note.press(200);
    assert_eq!(note.text(), b"ABCD\nEF");
    let lines: Vec<&[u8]> = note.lines(3).collect();
    assert_eq!(lines, [&b"ABC"[..], b"D", b"EF"]);
    note.press(edit::ENTER);
    assert_eq!(note.lines(3).last(), Some(&b""[..]));
    note.press(edit::DELETE);
    assert_eq!(note.text(), b"ABCD\nEF");

    for _ in 0..2 * edit::NOTE_MAX {
        note.press(b'X');
    }
    assert_eq!(note.text().len(), edit::NOTE_MAX);
    assert!(note.lines(0).count() > 0);

    note.load(b"HI\x08\0\xffTHERE");
    assert_eq!(note.text(), b"HITHERE");
    note.load(&[b'A'; 5000]);
    assert_eq!(note.text().len(), edit::NOTE_MAX);
}
