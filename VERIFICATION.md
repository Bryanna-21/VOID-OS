# Verification report (27 December 2026, drivers)

Run in QEMU 8.2.2 with rustc 1.97.0 and Python 3.12.3. **Nothing was run on physical
hardware.** The window mode and `tools/run-windows.bat` were not run for this change.

| Check | Result | Log |
|---|---|---|
| Host tests: kernel library and `libos` | 33 and 5, all pass | `logs/host-tests.log` |
| Host tests: `fs` and `drivers` | 15 and 24, all pass | `logs/host-tests.log` |
| On-boot self-test, AArch64 and ARMv7-A | 30 of 30 pass each | `logs/boot-*.log` |
| init and recovery shell tests, both | 14 of 14 pass each | `logs/shell-*.log` |
| Screen and touch tests, both | 18 of 18 pass each | `logs/ui-*.log` |
| Bootloader scenarios, both | 25 of 25 pass each | `logs/bootloader-*.log` |
| Disks in QEMU on virtio, SD and UFS, both | 38 of 38 pass each | `logs/disk-*.log` |
| Matrix: 17 configurations, 3 rounds | 51 of 51 pass | `logs/matrix.log` |
| Kernel stack overflow is caught and reported | yes | `logs/overflow.log` |
| `scripts/check.sh` (rustfmt, clippy `-D warnings`, no outside crates) | passes | not logged |

The disk tests cover a small SD card, a 4 GiB card, UFS, UFS behind a PCI bridge, and a
blank card that must stay untouched. `fsck.vfat` and `e2fsck` pass afterwards.

## Fixed in this change

The kernel never told a disk to commit its write cache, so on storage with such a cache a
recent write could be lost at power-off. Every change now flushes before the call returns.

## Not verified

- I2C, SPI, SDIO, touch, battery, power chip, display, network and modem code against
  anything but simulated chips and host tests.
- eMMC in the emulator (QEMU 8.2 has no eMMC device).
- Phone storage controllers. UFS on a phone also needs its maker's physical layer setup, and
  many phone SD/eMMC controllers differ from standard SDHCI.
- The GitHub workflows on GitHub's runners.
- Real power loss, long-running stability, and review by anyone other than the author.
