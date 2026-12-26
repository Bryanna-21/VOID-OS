# Verification report (26 December 2026, filesystems)

Run in QEMU 8.2.2 with rustc 1.97.0 and Python 3.12.3. **Nothing was run on physical
hardware.** The window mode and `tools/run-windows.bat` were not run for this change.

| Check | Result | Log |
|---|---|---|
| Host tests: kernel library and `libos` | 32 and 5, all pass | `logs/host-tests.log` |
| Host tests: `fs` and `drivers`, against `mkfs.vfat`, `mcopy`, `fsck.vfat`, `mke2fs`, `debugfs`, `e2fsck`, `sfdisk` | 14 and 3, all pass | `logs/host-tests.log` |
| On-boot self-test, AArch64 and ARMv7-A | 30 of 30 pass each | `logs/boot-*.log` |
| init and recovery shell tests, both | 14 of 14 pass each | `logs/shell-*.log` |
| Screen and touch tests, both | 18 of 18 pass each | `logs/ui-*.log` |
| Bootloader scenarios, both | 25 of 25 pass each | `logs/bootloader-*.log` |
| Disks in QEMU: FAT32, ext2, GPT, blank, unknown data, both | 21 of 21 pass each | `logs/disk-*.log` |
| Matrix: 17 configurations, 3 rounds | 51 of 51 pass | `logs/matrix.log` |
| Kernel stack overflow is caught and reported | yes | `logs/overflow.log` |
| `scripts/check.sh` (rustfmt, clippy `-D warnings`, no outside crates) | passes | not logged |

## Fixed in this change

The previous kernel formatted any data disk whose first sector was empty. An ext2 volume
looks like that, so attaching one would have destroyed it. A disk is now formatted only if
its first 68 KiB are zero.

## Not verified

- The GitHub workflows, including the new disk test step on GitHub's runners.
- Disks larger than the 56 MiB test images, and volumes made by Windows or Android.
- Real hardware, real power loss, long-running stability, and review by anyone other than
  the author.
