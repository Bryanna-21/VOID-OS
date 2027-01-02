# Verification report (2 January 2027, phone apps and shipping)

Run in QEMU 8.2.2 with rustc 1.97.1 (Ubuntu's package; CI pins 1.97.0) and Python 3, on Linux.
**Nothing was run on physical hardware.** The graphical window, `tools/run-windows.bat` and
building on Windows were not tried.

| Check | Result | Log |
|---|---|---|
| Host tests: kernel library, `libos`, `fs`, `drivers`, `boot`, `xtask` | all pass | `logs/host-tests.log` |
| On-boot self-test, AArch64 and ARMv7-A | 30 of 30 kernel checks and all program checks | `logs/boot-*.log` |
| Phone apps against a simulated modem, first-boot setup, factory reset, both | 29 of 29 pass each | `logs/phone-*.log` |
| Updates from inside the system, both | 13 of 13 pass each | `logs/update-*.log` |
| Screen and touch tests, both | 52 of 52 pass each | `logs/ui-*.log` |
| Screen lock, both | 27 of 27 pass each | `logs/lock-*.log` |
| Network, both | 43 of 43 pass each | `logs/net-*.log` |
| Shell and services, both | 24 of 24 pass each | `logs/shell-*.log` |
| Packages, both | 13 of 13 pass each | `logs/package-*.log` |
| Bootloader scenarios, both | 25 of 25 pass each | `logs/bootloader-*.log` |
| Disks in QEMU, both | 44 of 44 pass each | `logs/disk-*.log` |
| Soak, 10 rounds, both | free memory unchanged | `logs/soak-*.log` |
| Matrix: 17 configurations, 3 rounds | 51 of 51 pass | `logs/matrix.log` |
| `scripts/check.sh` | passes | not logged |
| `tools/android-image.py selftest` | passes | not logged |

## Not verified

- The GitHub workflows on GitHub's runners, including the new phone and update steps.
- Any real modem, SIM or network; calls have no sound.
- `tools/phone-info.sh` against a phone. Only its syntax was checked.
- A boot image made by `tools/android-image.py` on any phone or with Android's own tools.
- Erase interrupted by a power cut, and update interrupted by a power cut, end to end.
- A signed update from inside the system (`NEBULA_BOOT_PUBKEY` set).
- Review of the new code by anyone but the author.

## Open from earlier

Both were seen once and have no known cause. Neither showed in this run.

- On 32-bit, one GitHub run saw BridgeLine not report a saved bookmark after SAVE.
- One page load timed out once on a heavily overloaded machine.
