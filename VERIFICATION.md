# Verification report (29 December 2026, file management and several notes)

Run in QEMU 8.2.2 with rustc 1.97.0 and Python 3.12.3, on Linux. **Nothing was run on
physical hardware.** The graphical window, `tools/run-windows.bat` and building on Windows
were not tried.

| Check | Result | Log |
|---|---|---|
| Host tests: kernel library and `libos` | 34 and 9, all pass | `logs/host-tests.log` |
| Host tests: `fs`, `drivers`, `boot`, `xtask` | 15, 24, 3 and 4, all pass | `logs/host-tests.log` |
| On-boot self-test, AArch64 and ARMv7-A | 30 of 30 kernel and 49 of 49 program checks each | `logs/boot-*.log` |
| init and recovery shell tests, both | 17 of 17 pass each | `logs/shell-*.log` |
| Screen and touch tests, both | 38 of 38 pass each | `logs/ui-*.log` |
| Bootloader scenarios, both | 25 of 25 pass each | `logs/bootloader-*.log` |
| Disks in QEMU on virtio, SD and UFS, both | 44 of 44 pass each; Linux reads back the moved and copied files | `logs/disk-*.log` |
| Soak: 10 rounds of every app and a forced close, both | free memory unchanged | `logs/soak-*.log` |
| Matrix: 17 configurations, 3 rounds | 51 of 51 pass | `logs/matrix.log` |
| Kernel stack overflow is caught and reported | yes | `logs/overflow.log` |
| `scripts/check.sh` (rustfmt, clippy `-D warnings`, no outside crates) | passes | not logged |

## Not verified

- The GitHub workflows on GitHub's runners. The results of earlier runs could not be read.
- File operations interrupted by power loss. The write order was chosen for it, but no test
  cuts the power part way through.
- Long-running stability beyond the short soak above, and review by anyone but the author.
