# Verification report (25 December 2026, separate apps)

Run in QEMU 8.2.2 with rustc 1.97.0 and Python 3.12.3. **Nothing was run on physical
hardware.** The window mode was started without a visible window, and
`tools/run-windows.bat` has not been run at all.

| Check | Result | Log |
|---|---|---|
| Host tests (incl. SHA-512 and Ed25519 against OpenSSL and Wycheproof) | 35 of 35 pass | `logs/host-tests.log` |
| On-boot self-test, AArch64 and ARMv7-A | all pass, each | `logs/boot-*.log` |
| Bootloader scenarios, AArch64 and ARMv7-A | 25 of 25 pass each | `logs/bootloader-*.log` |
| Screen and touch tests, AArch64 and ARMv7-A | 16 of 16 pass each | `logs/ui-*.log` |
| Matrix: 17 configurations, 3 rounds | 51 of 51 pass | `logs/matrix.log` |
| Screen tests 3 more times each, held to one host core | pass | not logged |
| `scripts/check.sh` (rustfmt, clippy `-D warnings`, no outside crates) | passes | not logged |

## Screen tests

Five apps open as their own processes; the calculator, drawing, keyboard and DEL work; a
note survives reopening and a reboot; an app that reads kernel memory is stopped while the
launcher carries on; free memory (to the MB) is unchanged after twelve more launches;
Files cannot write with its read-only handle.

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
