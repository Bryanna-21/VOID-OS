//! FAT32 and ext2 against the standard Linux tools: volumes made by `mkfs.vfat`, `mcopy`
//! and `mke2fs` are read here, and volumes written here must pass `fsck.vfat` and
//! `e2fsck`. Needs dosfstools, mtools and e2fsprogs.
use nebula_drivers::storage::{BlockDevice, MemDisk, partitions};
use nebula_fs::cache::Cache;
use nebula_fs::ext2::Ext2;
use nebula_fs::fat32::Fat32;
use nebula_fs::nebfs;
use nebula_fs::{FileSystem, FsError, NAME_MAX, Vfs};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

struct Dir(PathBuf);
impl Dir {
    fn new(name: &str) -> Dir {
        let p = std::env::temp_dir().join(format!("nebula-fs-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        Dir(p)
    }
    fn file(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn run(program: &str, args: &[&str]) -> (bool, Vec<u8>) {
    let out = Command::new(program)
        .args(args)
        .env("PATH", "/usr/sbin:/sbin:/usr/bin:/bin")
        .env("MTOOLS_SKIP_CHECK", "1")
        .env("LC_ALL", "C.UTF-8")
        .output()
        .unwrap_or_else(|e| panic!("{program} is needed for this test: {e}"));
    let mut text = out.stdout;
    if !out.status.success() {
        text.extend_from_slice(&out.stderr);
    }
    (out.status.success(), text)
}

fn ok(program: &str, args: &[&str]) -> Vec<u8> {
    let (good, text) = run(program, args);
    assert!(
        good,
        "{program} {args:?}:\n{}",
        String::from_utf8_lossy(&text)
    );
    text
}

fn s(p: &Path) -> &str {
    p.to_str().unwrap()
}

fn pattern(len: usize, seed: u32) -> Vec<u8> {
    (0..len as u32)
        .map(|i| (i.wrapping_mul(31).wrapping_add(seed) % 251) as u8)
        .collect()
}

fn load(image: &Path) -> MemDisk {
    MemDisk(std::fs::read(image).unwrap())
}

fn contents(fs: &mut dyn FileSystem, path: &str) -> Vec<u8> {
    let node = fs
        .lookup(path.as_bytes())
        .unwrap_or_else(|e| panic!("{path}: {e:?}"));
    let mut out = vec![0; fs.size(node).unwrap() as usize];
    assert_eq!(fs.read(node, 0, &mut out).unwrap(), out.len());
    out
}

fn put(fs: &mut dyn FileSystem, path: &str, data: &[u8]) {
    let node = fs
        .create(path.as_bytes())
        .unwrap_or_else(|e| panic!("{path}: {e:?}"));
    fs.truncate(node).unwrap();
    assert_eq!(fs.write(node, 0, data), Ok(data.len()), "{path}");
}

fn names(fs: &mut dyn FileSystem) -> Vec<String> {
    let mut all = Vec::new();
    let mut out = [0; NAME_MAX];
    for i in 0.. {
        match fs.list(i, &mut out) {
            Ok(n) => all.push(String::from_utf8(out[..n].to_vec()).unwrap()),
            Err(FsError::NotFound) => break,
            Err(e) => panic!("list: {e:?}"),
        }
    }
    all.sort();
    all
}

const LONG: &str = "A long file name, with spaces.text";

fn fat_image(dir: &Dir, sectors_per_cluster: &str) -> PathBuf {
    let image = dir.file("fat.img");
    let _ = std::fs::remove_file(&image);
    ok(
        "mkfs.vfat",
        &[
            "-F",
            "32",
            "-s",
            sectors_per_cluster,
            "-C",
            s(&image),
            "40000",
        ],
    );
    image
}

fn fsck_fat(dir: &Dir, fs: &Fat32<MemDisk>) {
    let image = dir.file("check.img");
    std::fs::write(&image, &fs.disk.0).unwrap();
    ok("fsck.vfat", &["-n", s(&image)]);
}

/// What `mcopy` reads back from the written volume.
fn mcopy(dir: &Dir, path: &str) -> Vec<u8> {
    let image = dir.file("check.img");
    let out = dir.file("copied");
    let _ = std::fs::remove_file(&out);
    ok("mcopy", &["-i", s(&image), &format!("::/{path}"), s(&out)]);
    std::fs::read(out).unwrap()
}

#[test]
fn fat32_reads_what_linux_tools_wrote() {
    let dir = Dir::new("fat-read");
    let image = fat_image(&dir, "1");
    let big = pattern(200_000, 1);
    let host = dir.file("data");
    std::fs::write(&host, &big).unwrap();
    ok("mmd", &["-i", s(&image), "::/docs", "::/docs/deeper"]);
    for to in ["HELLO.TXT", "lower.txt", LONG, "docs/deeper/Grüße.bin"] {
        ok("mcopy", &["-i", s(&image), s(&host), &format!("::/{to}")]);
    }
    let mut fs = Fat32::mount(load(&image)).map_err(|e| e.0).unwrap();
    for path in [
        "HELLO.TXT",
        "hello.txt",
        "lower.txt",
        LONG,
        "docs/deeper/Grüße.bin",
    ] {
        assert_eq!(contents(&mut fs, path), big, "{path}");
    }
    assert_eq!(
        names(&mut fs),
        [LONG, "HELLO.TXT", "docs/deeper/Grüße.bin", "lower.txt"]
    );
    assert_eq!(fs.lookup(b"docs"), Err(FsError::IsDirectory));
    assert_eq!(fs.lookup(b"HELLO.TXT/x"), Err(FsError::NotDirectory));
    assert_eq!(fs.lookup(b"missing"), Err(FsError::NotFound));
}

#[test]
fn fat32_writes_pass_fsck() {
    let dir = Dir::new("fat-write");
    for spc in ["1", "8"] {
        let image = fat_image(&dir, spc);
        let mut fs = Fat32::mount(load(&image)).map_err(|e| e.0).unwrap();
        let free = fs.free_bytes().unwrap();
        fs.mkdir(b"sys").unwrap();
        fs.mkdir(b"sys/sub directory").unwrap();
        assert_eq!(fs.mkdir(b"SYS"), Err(FsError::Exists));
        let big = pattern(150_000, 2);
        put(&mut fs, "sys/big.bin", &big);
        put(&mut fs, "UPPER.TXT", b"short name");
        put(&mut fs, LONG, b"long name");
        put(&mut fs, "sys/sub directory/Ünï.txt", b"unicode");
        // Enough long names to need several directory clusters, with similar aliases.
        for i in 0..150 {
            put(
                &mut fs,
                &format!("sys/a rather long name {i}.dat"),
                &pattern(i, 3),
            );
        }
        // A gap is filled with zeros.
        let node = fs.create(b"gap").unwrap();
        fs.write(node, 5000, b"end").unwrap();
        let mut expected = vec![0; 5000];
        expected.extend_from_slice(b"end");
        assert_eq!(contents(&mut fs, "gap"), expected);
        // Overwrite in the middle across cluster borders.
        let node = fs.lookup(b"sys/big.bin").unwrap();
        fs.write(node, 1000, &[9; 9000]).unwrap();
        let mut big = big;
        big[1000..10_000].fill(9);
        for bad in ["a:b", "a?", "trailing.", "trailing ", "", "sys/.."] {
            assert_eq!(fs.create(bad.as_bytes()), Err(FsError::BadName), "{bad:?}");
        }
        fsck_fat(&dir, &fs);
        assert_eq!(mcopy(&dir, "sys/big.bin"), big);
        assert_eq!(mcopy(&dir, LONG), b"long name");
        assert_eq!(mcopy(&dir, "gap"), expected);
        assert_eq!(mcopy(&dir, "sys/sub directory/Ünï.txt"), b"unicode");
        assert_eq!(
            mcopy(&dir, "sys/a rather long name 149.dat"),
            pattern(149, 3)
        );

        assert_eq!(fs.remove(b"sys"), Err(FsError::NotEmpty));
        for name in names(&mut fs) {
            fs.remove(name.as_bytes()).unwrap();
        }
        fs.remove(b"sys/sub directory").unwrap();
        fs.remove(b"sys").unwrap();
        assert!(names(&mut fs).is_empty());
        fsck_fat(&dir, &fs);
        // Only the root directory keeps the clusters it grew by.
        assert!(free - fs.free_bytes().unwrap() < 64 * 1024, "space leaked");
    }
}

#[test]
fn fat32_full_disk_stays_consistent() {
    let dir = Dir::new("fat-full");
    let image = fat_image(&dir, "1");
    let mut fs = Fat32::mount(load(&image)).map_err(|e| e.0).unwrap();
    put(&mut fs, "keep", b"kept");
    let huge = vec![5; 41 << 20];
    let node = fs.create(b"huge").unwrap();
    assert_eq!(fs.write(node, 0, &huge), Err(FsError::NoSpace));
    assert_eq!(fs.size(node), Ok(0));
    fsck_fat(&dir, &fs);
    let free = fs.free_bytes().unwrap() as usize;
    assert_eq!(fs.write(node, 0, &huge[..free]), Ok(free));
    assert_eq!(fs.mkdir(b"d"), Err(FsError::NoSpace));
    let mut made = 0;
    while fs
        .create(format!("filler with a long name {made}").as_bytes())
        .is_ok()
    {
        made += 1;
        assert!(made < 1000);
    }
    assert_eq!(contents(&mut fs, "keep"), b"kept");
    fsck_fat(&dir, &fs);
}

fn ext2_image(dir: &Dir, block: &str, from: Option<&Path>) -> PathBuf {
    let image = dir.file("ext2.img");
    let _ = std::fs::remove_file(&image);
    let mut args = vec!["-q", "-F", "-t", "ext2", "-b", block];
    if let Some(from) = from {
        args.extend(["-d", s(from)]);
    }
    let size = if block == "1024" { "24000" } else { "8000" };
    args.extend([s(&image), size]);
    ok("mke2fs", &args);
    image
}

fn fsck_ext2(dir: &Dir, fs: &Ext2<MemDisk>) {
    let image = dir.file("check.img");
    std::fs::write(&image, &fs.disk.0).unwrap();
    ok("e2fsck", &["-f", "-n", s(&image)]);
}

fn debugfs(dir: &Dir, path: &str) -> Vec<u8> {
    let image = dir.file("check.img");
    let out = dir.file("dumped");
    let _ = std::fs::remove_file(&out);
    ok(
        "debugfs",
        &["-R", &format!("dump \"{path}\" \"{}\"", s(&out)), s(&image)],
    );
    std::fs::read(out).unwrap()
}

#[test]
fn ext2_reads_what_linux_tools_wrote() {
    let dir = Dir::new("ext2-read");
    let root = dir.file("root");
    std::fs::create_dir_all(root.join("docs/deeper")).unwrap();
    std::fs::create_dir_all(root.join("only-link")).unwrap();
    let big = pattern(400_000, 4);
    std::fs::write(root.join("docs/deeper/big.bin"), &big).unwrap();
    std::fs::write(root.join(LONG), b"hi").unwrap();
    std::os::unix::fs::symlink("nowhere", root.join("only-link/link")).unwrap();
    for block in ["1024", "4096"] {
        let image = ext2_image(&dir, block, Some(&root));
        let mut fs = Ext2::mount(load(&image)).map_err(|e| e.0).unwrap();
        assert_eq!(contents(&mut fs, "docs/deeper/big.bin"), big);
        assert_eq!(contents(&mut fs, LONG), b"hi");
        assert_eq!(names(&mut fs), [LONG, "docs/deeper/big.bin"]);
        // The symbolic link is not shown, but it is not lost either.
        assert_eq!(fs.remove(b"only-link"), Err(FsError::NotEmpty));
        assert_eq!(fs.create(b"only-link/link"), Err(FsError::Exists));
    }
}

#[test]
fn ext2_writes_pass_e2fsck() {
    let dir = Dir::new("ext2-write");
    for block in ["1024", "4096"] {
        let image = ext2_image(&dir, block, None);
        let mut fs = Ext2::mount(load(&image)).map_err(|e| e.0).unwrap();
        assert!(!fs.read_only);
        let free = fs.free_bytes().unwrap();
        fs.mkdir(b"sys").unwrap();
        fs.mkdir(b"sys/sub").unwrap();
        // Past the double indirect boundary with 1 KiB blocks.
        let big = pattern(600_000, 5);
        put(&mut fs, "sys/big.bin", &big);
        put(&mut fs, LONG, b"long name");
        for i in 0..200 {
            put(&mut fs, &format!("sys/sub/file number {i}"), &pattern(i, 6));
        }
        let node = fs.create(b"sparse").unwrap();
        fs.write(node, 2_000_000, b"end").unwrap();
        assert_eq!(fs.size(node), Ok(2_000_003));
        let mut some = [1; 8];
        assert_eq!(fs.read(node, 1_000_000, &mut some), Ok(8));
        assert_eq!(some, [0; 8]);
        fsck_ext2(&dir, &fs);
        assert_eq!(debugfs(&dir, "/sys/big.bin"), big);
        assert_eq!(debugfs(&dir, "/sys/sub/file number 199"), pattern(199, 6));

        for i in (0..200).step_by(2) {
            fs.remove(format!("sys/sub/file number {i}").as_bytes())
                .unwrap();
        }
        for i in 0..50 {
            put(&mut fs, &format!("sys/sub/reused {i}"), b"x");
        }
        fsck_ext2(&dir, &fs);
        assert_eq!(fs.remove(b"sys"), Err(FsError::NotEmpty));
        for name in names(&mut fs) {
            fs.remove(name.as_bytes()).unwrap();
        }
        fs.remove(b"sys/sub").unwrap();
        fs.remove(b"sys").unwrap();
        fsck_ext2(&dir, &fs);
        // The root directory may have grown.
        assert!(free - fs.free_bytes().unwrap() <= 2 * 4096, "space leaked");
    }
}

#[test]
fn ext2_full_disk_stays_consistent() {
    let dir = Dir::new("ext2-full");
    let image = ext2_image(&dir, "1024", None);
    let mut fs = Ext2::mount(load(&image)).map_err(|e| e.0).unwrap();
    let node = fs.create(b"huge").unwrap();
    assert_eq!(fs.write(node, 0, &vec![7; 30 << 20]), Err(FsError::NoSpace));
    assert_eq!(fs.mkdir(b"d"), Err(FsError::NoSpace));
    let mut made = 0;
    // Until the directory needs a block it cannot have, or the inodes run out.
    while fs
        .create(format!("a name long enough to fill blocks {made}").as_bytes())
        .is_ok()
    {
        made += 1;
        assert!(made < 100_000);
    }
    fsck_ext2(&dir, &fs);
    fs.remove(b"huge").unwrap();
    fs.mkdir(b"d").unwrap();
    fsck_ext2(&dir, &fs);
}

#[test]
fn ext2_refuses_what_it_does_not_understand() {
    let dir = Dir::new("ext2-refuse");
    let image = dir.file("ext4.img");
    ok("mke2fs", &["-q", "-F", "-t", "ext4", s(&image), "8000"]);
    assert_eq!(
        Ext2::mount(load(&image)).err().map(|e| e.0),
        Some(FsError::Unsupported)
    );
    assert_eq!(
        Ext2::mount(MemDisk::new(100)).err().map(|e| e.0),
        Some(FsError::NotFormatted)
    );
    assert_eq!(
        Fat32::mount(MemDisk::new(100)).err().map(|e| e.0),
        Some(FsError::NotFormatted)
    );
}

struct Random(u64);
impl Random {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
}

/// Random operations, compared with a model after each one.
fn random_operations(fs: &mut dyn FileSystem, seed: u64) -> BTreeMap<String, Vec<u8>> {
    let mut model: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut r = Random(seed);
    fs.mkdir(b"d").unwrap();
    for step in 0..1500u32 {
        let n = r.below(30);
        let path = match n % 3 {
            0 => format!("f{n}"),
            1 => format!("d/file {n}.data"),
            _ => format!("d/N{n}"),
        };
        match r.below(6) {
            0 => {
                let there = model.remove(&path).is_some();
                assert_eq!(fs.remove(path.as_bytes()).is_ok(), there, "{step} {path}");
            }
            1 => {
                if model.contains_key(&path) {
                    let node = fs.lookup(path.as_bytes()).unwrap();
                    fs.truncate(node).unwrap();
                    model.get_mut(&path).unwrap().clear();
                }
            }
            _ => {
                let node = fs.create(path.as_bytes()).unwrap();
                let at = r.below(20_000);
                let data = pattern(r.below(12_000) + 1, step);
                fs.write(node, at as u64, &data).unwrap();
                let file = model.entry(path.clone()).or_default();
                file.resize(file.len().max(at + data.len()), 0);
                file[at..at + data.len()].copy_from_slice(&data);
            }
        }
        if let Some(expected) = model.get(&path) {
            assert_eq!(&contents(fs, &path), expected, "{step} {path}");
        }
    }
    for (path, expected) in &model {
        assert_eq!(&contents(fs, path), expected, "{path}");
    }
    assert_eq!(names(fs), model.keys().cloned().collect::<Vec<_>>());
    model
}

#[test]
fn random_operations_match_a_model() {
    let dir = Dir::new("random");
    for seed in [1, 99, 12345] {
        let image = fat_image(&dir, "1");
        let mut fs = Fat32::mount(load(&image)).map_err(|e| e.0).unwrap();
        random_operations(&mut fs, seed);
        fsck_fat(&dir, &fs);
        let image = ext2_image(&dir, "1024", None);
        let mut fs = Ext2::mount(load(&image)).map_err(|e| e.0).unwrap();
        random_operations(&mut fs, seed);
        fsck_ext2(&dir, &fs);
    }
}

/// A damaged disk may give errors, never a crash or a hang.
#[test]
fn damaged_volumes_do_not_panic() {
    let dir = Dir::new("damage");
    let mut r = Random(7);
    let exercise = |fs: &mut dyn FileSystem| {
        let mut out = [0; NAME_MAX];
        let mut data = vec![0; 3000];
        for i in 0..8 {
            if let Ok(n) = fs.list(i, &mut out) {
                if let Ok(node) = fs.lookup(&out[..n]) {
                    let _ = fs.read(node, 0, &mut data);
                    let _ = fs.write(node, 2000, &data);
                    let _ = fs.truncate(node);
                }
                let _ = fs.remove(&out[..n]);
            }
        }
        let _ = fs.mkdir(b"new");
        let _ = fs
            .create(b"new/file with a long name")
            .and_then(|n| fs.write(n, 0, &data));
        let _ = fs.free_bytes();
    };

    let image = fat_image(&dir, "1");
    let mut fs = Fat32::mount(load(&image)).map_err(|e| e.0).unwrap();
    fs.mkdir(b"d").unwrap();
    put(&mut fs, "d/one file", &pattern(3000, 1));
    put(&mut fs, "two", &pattern(3000, 2));
    let good = fs.disk.0.clone();
    // The boot sector, the start of the first FAT and the first directories.
    let fat = 32 * 512;
    let data = good.windows(11).position(|w| w == b"D~1        ").unwrap();
    for _ in 0..1500 {
        let mut bad = good.clone();
        for _ in 0..6 {
            let at = match r.below(5) {
                0 => r.below(96),
                1 => fat + r.below(128),
                _ => data + r.below(4096),
            };
            bad[at] ^= 1 << r.below(8);
        }
        if let Ok(mut fs) = Fat32::mount(MemDisk(bad)) {
            exercise(&mut fs);
        }
    }

    let image = ext2_image(&dir, "1024", None);
    let mut fs = Ext2::mount(load(&image)).map_err(|e| e.0).unwrap();
    fs.mkdir(b"d").unwrap();
    put(&mut fs, "d/one file", &pattern(20_000, 1));
    put(&mut fs, "two", &pattern(3000, 2));
    let good = fs.disk.0.clone();
    let table =
        |o: usize| u32::from_le_bytes(good[2048 + o..][..4].try_into().unwrap()) as usize * 1024;
    let root = good.windows(8).position(|w| w == b"one file").unwrap();
    for _ in 0..1500 {
        let mut bad = good.clone();
        for _ in 0..6 {
            let at = match r.below(6) {
                0 => 1024 + r.below(100),
                1 => 2048 + r.below(64),
                2 => table(0) + r.below(64),
                3 => table(8) + r.below(2048),
                _ => root - 100 + r.below(200),
            };
            bad[at] ^= 1 << r.below(8);
        }
        if let Ok(mut fs) = Ext2::mount(MemDisk(bad)) {
            exercise(&mut fs);
        }
    }
}

#[test]
fn vfs_joins_volumes_and_handles_go_stale() {
    let dir = Dir::new("vfs");
    let root = nebfs::Fs::format(Cache::new(MemDisk::new(4096), 32), 64).unwrap();
    let mut vfs = Vfs::new(Box::new(root));
    let image = fat_image(&dir, "1");
    let fat = Fat32::mount(Cache::new(load(&image), 8))
        .map_err(|e| e.0)
        .unwrap();
    vfs.mount("disk1", Box::new(fat)).unwrap();
    assert_eq!(
        vfs.mount(
            "disk1",
            Box::new(nebfs::Fs::format(MemDisk::new(64), 8).unwrap())
        ),
        Err(FsError::Exists)
    );

    let a = vfs.create(b"note").unwrap();
    let b = vfs.create(b"mnt/disk1/note").unwrap();
    assert_ne!(a, b);
    assert_eq!(vfs.create(b"note"), Ok(a));
    vfs.write(a, 0, b"root").unwrap();
    vfs.write(b, 0, b"other disk").unwrap();
    let mut out = [0; 32];
    assert_eq!(vfs.read(a, 0, &mut out), Ok(4));
    assert_eq!(vfs.read(b, 0, &mut out), Ok(10));
    let mut name = [0; NAME_MAX];
    assert_eq!(vfs.list(1, &mut name), Ok(14));
    assert_eq!(&name[..14], b"mnt/disk1/note");
    assert_eq!(vfs.lookup(b"mnt/disk2/note"), Err(FsError::NotFound));
    assert_eq!(vfs.lookup(b"mnt/disk1"), Err(FsError::IsDirectory));
    vfs.remove(b"mnt/disk1/note").unwrap();
    assert_eq!(vfs.size(b), Err(FsError::NotFound));
    let c = vfs.create(b"mnt/disk1/again").unwrap();
    assert_eq!(
        vfs.size(b),
        Err(FsError::NotFound),
        "still stale after reuse"
    );
    assert_ne!(b, c);
    vfs.flush().unwrap();
}

#[test]
fn cache_is_write_through_and_bounded() {
    let mut c = Cache::new(MemDisk::new(16), 2);
    let mut b = [0; 512];
    for lba in 0..16 {
        c.write(lba, &[lba as u8; 512]).unwrap();
        c.read(15 - lba, &mut b).unwrap();
    }
    for lba in 0..16 {
        c.read(lba, &mut b).unwrap();
        assert_eq!(b, [lba as u8; 512]);
    }
}

#[test]
fn gpt_tables_written_by_sfdisk_are_read() {
    let dir = Dir::new("gpt");
    let image = dir.file("gpt.img");
    std::fs::write(&image, vec![0; 8 << 20]).unwrap();
    let script = dir.file("script");
    std::fs::write(
        &script,
        "label: gpt\nstart=2048, size=4096\nstart=8192, size=2048\n",
    )
    .unwrap();
    ok(
        "sh",
        &[
            "-c",
            &format!("sfdisk -q '{}' < '{}'", s(&image), s(&script)),
        ],
    );
    let expected = [(2048, 4096), (8192, 2048)];
    let mut d = load(&image);
    assert_eq!(partitions(&mut d), expected);
    // A damaged first copy: the one at the end of the disk is used.
    d.0[512 + 40] ^= 1;
    assert_eq!(partitions(&mut d), expected);
    let last = d.0.len() - 512;
    d.0[last + 40] ^= 1;
    assert!(partitions(&mut d).is_empty(), "both copies damaged");
}

/// A disk that counts how often it is told to make writes durable.
struct Counting(MemDisk, std::rc::Rc<std::cell::Cell<u32>>);

impl BlockDevice for Counting {
    fn sectors(&self) -> u64 {
        self.0.sectors()
    }
    fn read(
        &mut self,
        lba: u64,
        buf: &mut [u8; 512],
    ) -> nebula_drivers::storage::block::Result<()> {
        self.0.read(lba, buf)
    }
    fn write(&mut self, lba: u64, buf: &[u8; 512]) -> nebula_drivers::storage::block::Result<()> {
        self.0.write(lba, buf)
    }
    fn flush(&mut self) -> nebula_drivers::storage::block::Result<()> {
        self.1.set(self.1.get() + 1);
        Ok(())
    }
}

#[test]
fn every_change_is_flushed_before_the_call_returns() {
    let flushes = std::rc::Rc::new(std::cell::Cell::new(0));
    let disk = Counting(MemDisk::new(4096), flushes.clone());
    let mut vfs = Vfs::new(Box::new(nebfs::Fs::format(disk, 64).unwrap()));
    let mut last = flushes.get();
    let mut flushed = |what: &str| {
        assert!(flushes.get() > last, "{what} was not flushed");
        last = flushes.get();
    };
    let file = vfs.create(b"note").unwrap();
    flushed("create");
    vfs.write(file, 0, b"text").unwrap();
    flushed("write");
    vfs.truncate(file).unwrap();
    flushed("truncate");
    vfs.remove(b"note").unwrap();
    flushed("remove");
}
