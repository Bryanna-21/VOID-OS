use nebula_drivers::storage::{BlockDevice, BlockError};
use nebula_fs::nebfs::{BLOCK, Fs};
use nebula_fs::{FsError, NAME_MAX};

struct Mem(Vec<[u8; BLOCK]>, usize);
impl BlockDevice for Mem {
    fn sectors(&self) -> u64 {
        self.0.len() as u64
    }
    fn read(&mut self, n: u64, b: &mut [u8; BLOCK]) -> Result<(), BlockError> {
        *b = *self.0.get(n as usize).ok_or(BlockError::OutOfRange)?;
        Ok(())
    }
    fn write(&mut self, n: u64, b: &[u8; BLOCK]) -> Result<(), BlockError> {
        self.1 = self.1.checked_sub(1).ok_or(BlockError::Io)?; // injected power cut
        *self.0.get_mut(n as usize).ok_or(BlockError::OutOfRange)? = *b;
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
