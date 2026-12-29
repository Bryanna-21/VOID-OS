# Verification report (29 December 2026, services, process monitor, power, date and time)

Run in QEMU 8.2.2 with rustc 1.97.0 and Python 3.12.3, on Linux. **Nothing was run on
physical hardware.** The graphical window, `tools/run-windows.bat` and building on Windows
were not tried.

| Check | Result | Log |
|---|---|---|
| Host tests: kernel library and `libos` | 34 and 10, all pass | `logs/host-tests.log` |
| Host tests: `fs`, `drivers`, `boot`, `xtask` | 15, 24, 3 and 4, all pass | `logs/host-tests.log` |
| On-boot self-test, AArch64 and ARMv7-A | 30 of 30 kernel and 51 of 51 program checks each | `logs/boot-*.log` |
| Shell, services, restart and power off, both | 24 of 24 pass each | `logs/shell-*.log` |
| Screen and touch tests, both | 45 of 45 pass each | `logs/ui-*.log` |
| Bootloader scenarios, both | 25 of 25 pass each | `logs/bootloader-*.log` |
| Disks in QEMU on virtio, SD and UFS, both | 44 of 44 pass each | `logs/disk-*.log` |
| Soak: 10 rounds of every app and a forced close, both | free memory unchanged | `logs/soak-*.log` |
| Matrix: 17 configurations, 3 rounds | 51 of 51 pass | `logs/matrix.log` |
| Kernel stack overflow is caught and reported | yes | `logs/overflow.log` |
| `scripts/check.sh` (rustfmt, clippy `-D warnings`, no outside crates) | passes | not logged |

## Not verified

- The GitHub workflows on GitHub's runners. The results of earlier runs could not be read.
- Restart and power off on real firmware: only QEMU's has been tried.
- The soak test does not open SYSTEM.
- Review by anyone but the author.
