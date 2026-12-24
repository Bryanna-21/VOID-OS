# Verification report (24 December 2026)

Run in QEMU 8.2.2 with rustc 1.97.0. **Nothing was run on physical hardware.** The first
GitHub runs failed in the bootloader tests: `mkboot.py` rejected its own arguments on
Python older than 3.13 (Ubuntu 24.04 has 3.12), and the earlier local runs had used 3.13.
Fixed; the checks, self-tests, bootloader tests and matrix were rerun with Python 3.12.3.

| Check | Result | Log |
|---|---|---|
| Host tests (incl. SHA-512 and Ed25519 against OpenSSL and Wycheproof) | 30 of 30 pass | `logs/host-tests.log` |
| On-boot self-test, AArch64 and ARMv7-A | 30 of 30 pass each | `logs/boot-*.log` |
| Bootloader scenarios, AArch64 and ARMv7-A | 25 of 25 pass each | `logs/bootloader-*.log` |
| Matrix: 17 configurations, 3 rounds | 51 of 51 pass | `logs/matrix.log` |
| `scripts/check.sh` (rustfmt, clippy `-D warnings`, no outside crates) | passes | not logged |
| Workflow files with `actionlint` | no findings | not logged |

## Bootloader scenarios

Boots slot A; marks it good; three tries for a hanging update, then fallback; a good
update; a damaged image; both slots damaged; a second data disk attached in either order;
with a key built in, a signed image boots and wrongly signed or unsigned ones are refused.

The Ed25519 verifier also agreed with OpenSSL on 6,000 further random signatures (one-off
run). Its first version accepted a small-order public key; that is fixed and tested.

The second-disk case found a real bug: a reused virtio queue page made the loader miss the
boot disk. It is fixed, and the test fails without the fix.

## Not verified

Real hardware, cache behaviour, rollback of signed images, long-running stability,
and any review by someone other than the author.
