# Verification report (28 December 2026, time, settings and roadmap audit)

Run in QEMU 8.2.2 with rustc 1.97.0 and Python 3.12.3, on Linux. **Nothing was run on
physical hardware.** The graphical window, `tools/run-windows.bat` and building on Windows
were not tried.

| Check | Result | Log |
|---|---|---|
| Host tests: kernel library and `libos` | 34 and 9, all pass | `logs/host-tests.log` |
| Host tests: `fs`, `drivers`, `boot`, `xtask` | 15, 24, 3 and 4, all pass | `logs/host-tests.log` |
| On-boot self-test, AArch64 and ARMv7-A | 30 of 30 kernel and 45 of 45 program checks each | `logs/boot-*.log` |
| init and recovery shell tests, both | 14 of 14 pass each | `logs/shell-*.log` |
| Screen and touch tests, both | 30 of 30 pass each | `logs/ui-*.log` |
| Bootloader scenarios, both | 25 of 25 pass each | `logs/bootloader-*.log` |
| Disks in QEMU on virtio, SD and UFS, both | 39 of 39 pass each | `logs/disk-*.log` |
| Soak: 10 rounds of every app and a forced close, both | free memory unchanged | `logs/soak-*.log` |
| Matrix: 17 configurations, 3 rounds | 51 of 51 pass | `logs/matrix.log` |
| Kernel stack overflow is caught and reported | yes | `logs/overflow.log` |
| `scripts/check.sh` (rustfmt, clippy `-D warnings`, no outside crates) | passes | not logged |
| `scripts/sbom.py` | 10 packages, none from outside | not logged |

## Not verified

- The GitHub workflows on GitHub's runners, including the new `soak.yml`, `sbom.yml` and the
  changed `release.yml`. The results of earlier runs could not be read.
- The clock on real hardware; only QEMU's PL031 was used.
- Long-running stability beyond the short soak above, and review by anyone but the author.
