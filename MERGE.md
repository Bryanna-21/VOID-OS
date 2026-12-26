# Adding the filesystems

The zip holds only new and changed files, with paths from the repository root. One file
moved (`kernel/src/fs/nebfs.rs` is now `fs/src/nebfs.rs`), so remove the old one first.

```sh
cd /c/Users/bryan/Downloads &&
git clone -b nebula-kernel-0.2.0 https://github.com/Bryanna-21/VOID-OS.git void-os-filesystems &&
cd void-os-filesystems &&
git switch -c filesystems &&
git rm -q kernel/src/fs/nebfs.rs &&
unzip -oq ../void-os-fs.zip &&
git add -A &&
git update-index --chmod=+x tools/disk-test.py &&
git commit -qm "Add fs crate: VFS, FAT32, ext2; stop formatting ext2 disks" &&
git -c http.version=HTTP/1.1 push -u origin filesystems
```
