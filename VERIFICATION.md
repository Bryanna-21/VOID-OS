# Verification report (1 January 2027, networking and apps)

Run in QEMU 8.2.2 with rustc 1.97.0 and Python 3.12.3, on Linux. **Nothing was run on
physical hardware.** The graphical window, `tools/run-windows.bat` and building on Windows
were not tried.

| Check | Result | Log |
|---|---|---|
| Host tests: kernel library and `libos` | 46 and 17, all pass | `logs/host-tests.log` |
| Host tests: `fs`, `drivers`, `boot`, `xtask` | 15, 24, 3 and 7, all pass | `logs/host-tests.log` |
| On-boot self-test, AArch64 and ARMv7-A | 30 of 30 kernel and 52 of 52 program checks each | `logs/boot-*.log` |
| Network: shell, BridgeLine, Store, Guardian, search, both | 43 of 43 pass each | `logs/net-*.log` |
| Shell, services, restart and power off, both | 24 of 24 pass each | `logs/shell-*.log` |
| Screen and touch tests, both | 52 of 52 pass each | `logs/ui-*.log` |
| Packages, with and without a signing key, both | 13 of 13 pass each | `logs/package-*.log` |
| Bootloader scenarios, both | 25 of 25 pass each | `logs/bootloader-*.log` |
| Disks in QEMU on virtio, SD and UFS, both | 44 of 44 pass each | `logs/disk-*.log` |
| Soak: 10 rounds of every app, one of them installed, and a forced close, both | free memory unchanged | `logs/soak-*.log` |
| Matrix: 17 configurations, 3 rounds | 51 of 51 pass | `logs/matrix.log` |
| Kernel stack overflow is caught and reported | yes | `logs/overflow.log` |
| `scripts/check.sh` (rustfmt, clippy `-D warnings`, no outside crates) | passes | not logged |

## Not verified

- The GitHub workflows on GitHub's runners, including the new network test step.
- DNS from end to end, and any server outside the test machine.
- A lost, reordered or hostile network beyond what the host tests imitate.
- Review of the network stack by anyone but the author.
