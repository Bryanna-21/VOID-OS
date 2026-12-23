# Verification report (23 December 2026)

Run in QEMU 8.2.2 with rustc 1.97.0. **Nothing was run on physical hardware, and the
GitHub workflows have not yet run on GitHub.**

| Check | Result | Log |
|---|---|---|
| Host tests | 28 of 28 pass | `logs/host-tests.log` |
| On-boot self-test, AArch64 and ARMv7-A | 30 of 30 pass each | `logs/boot-*.log` |
| Bootloader scenarios, AArch64 and ARMv7-A | 18 of 18 pass each | `logs/bootloader-*.log` |
| Matrix: 17 configurations, 3 rounds | 51 of 51 pass | `logs/matrix.log` |
| `scripts/check.sh` (rustfmt, clippy `-D warnings`, no outside crates) | passes | not logged |
| Workflow files with `actionlint` | no findings | not logged |

## Bootloader scenarios

Boots slot A; marks it good; three tries for a hanging update, then fallback; a good
update; a damaged image; both slots damaged; a second data disk attached in either order.

The second-disk case found a real bug: a reused virtio queue page made the loader miss the
boot disk. It is fixed, and the test fails without the fix.

## Not verified

Real hardware, cache behaviour, signatures (not implemented), long-running stability,
and any review by someone other than the author.
