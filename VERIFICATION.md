# Verification report (27 December 2026, boot layout and xtask)

Run in QEMU 8.2.2 with rustc 1.97.0 and Python 3.12.3, on Linux. **Nothing was run on
physical hardware.** The graphical window, `tools/run-windows.bat` and `cargo xtask` on
Windows were not tried.

| Check | Result | Log |
|---|---|---|
| Host tests: kernel library and `libos` | 33 and 5, all pass | `logs/host-tests.log` |
| Host tests: `fs`, `drivers`, `boot`, `xtask` | 15, 24, 3 and 4, all pass | `logs/host-tests.log` |
| On-boot self-test, AArch64 and ARMv7-A | 30 of 30 pass each | `logs/boot-*.log` |
| init and recovery shell tests, both | 14 of 14 pass each | `logs/shell-*.log` |
| Screen and touch tests, both | 18 of 18 pass each | `logs/ui-*.log` |
| Bootloader scenarios, both | 25 of 25 pass each | `logs/bootloader-*.log` |
| Disks in QEMU on virtio, SD and UFS, both | 38 of 38 pass each | `logs/disk-*.log` |
| Matrix: 17 configurations, 3 rounds | 51 of 51 pass | `logs/matrix.log` |
| Kernel stack overflow is caught and reported | yes | `logs/overflow.log` |
| `scripts/check.sh` (rustfmt, clippy `-D warnings`, no outside crates) | passes | not logged |

By hand: disks from `cargo xtask mkimg` are byte for byte those of `mkboot.py`, unsigned
and signed, and the loader and disk out of `cargo xtask package-zip` boot and pass the
self-test.

## Fixed in this change

- The loader did not check reserved memory or the device tree against its own address.
- A release built with a signing key shipped unsigned disk images that its own loader
  would refuse.
- Git on Windows rewrote line endings to CRLF on checkout, which breaks the shell scripts.

## Not verified

- The GitHub workflows on GitHub's runners.
- The new loader checks in QEMU (they are covered by host tests only).
- Real hardware, real power loss, long-running stability, and review by anyone other than
  the author.
