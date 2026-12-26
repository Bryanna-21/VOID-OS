# Verification report (25 December 2026, kernel/ and userspace/ layout)

Run in QEMU 8.2.2 with rustc 1.97.0 and Python 3.12.3. **Nothing was run on physical
hardware.** The window mode was started without a visible window, and
`tools/run-windows.bat` has not been run at all.

| Check | Result | Log |
|---|---|---|
| Host tests: kernel library and `libos` | 34 and 5, all pass | `logs/host-tests.log` |
| On-boot self-test, AArch64 and ARMv7-A | 30 of 30 pass each (37 user-space checks inside) | `logs/boot-*.log` |
| init and recovery shell tests, both | 14 of 14 pass each | `logs/shell-*.log` |
| Screen and touch tests, both | 18 of 18 pass each | `logs/ui-*.log` |
| Bootloader scenarios, both | 25 of 25 pass each | `logs/bootloader-*.log` |
| Matrix: 17 configurations, 3 rounds | 51 of 51 pass | `logs/matrix.log` |
| Kernel stack overflow is caught and reported | yes | `logs/overflow.log` |
| `scripts/check.sh` (rustfmt, clippy `-D warnings`, no outside crates) | passes | not logged |

## Not verified

- The GitHub workflows themselves, including the release packaging on a tag.
- Toolchain installation from `rust-toolchain.toml`: the tests used an already installed
  1.97.0. `cargo run` and the build were checked with `-Zbuild-std`, not with rustup's
  precompiled bare-metal targets.
- Real hardware, cache behaviour, long-running stability, and review by anyone other than
  the author.
