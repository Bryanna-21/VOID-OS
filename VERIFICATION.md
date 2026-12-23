# Verification report (22 December 2026)

Everything below ran in QEMU 8.2.2 with rustc 1.97.0. **Nothing was run on physical
hardware.**

## Results

| Check | Result | Log |
|---|---|---|
| Host unit tests (parser incl. every truncation and 20,000 bit-flipped inputs, allocator, page encodings, scheduler, pointer checks) | 17 of 17 pass | `logs/host-tests.log` |
| On-boot self-test, AArch64 | 31 of 31 pass | `logs/boot-aarch64.log` |
| On-boot self-test, ARMv7-A | 31 of 31 pass | `logs/boot-armv7.log` |
| Matrix: 13 configurations, 3 rounds each | 39 of 39 pass | `logs/matrix.log` |
| GICv3 machine | refused with a clear message, as intended | `logs/gicv3-refusal.log` |
| clippy `-D warnings` (host and both targets), rustfmt | clean | not logged |

The matrix covers Cortex-A53, A57, A72, A7 and A15; 64 MiB to 2 GiB of RAM; 1, 4 and 8
CPUs (only one is used); and entry from EL2/HYP.

## Do the tests catch bugs?

Faults were injected into a scratch copy to see whether the self-test notices. These runs
were made before the final lint and formatting pass.

| Injected fault | Caught |
|---|---|
| Read-only data mapped writable (AArch64, ARMv7) | yes |
| A process can see other processes' stacks (AArch64, ARMv7) | yes |
| User pointer check removed (both) | yes |
| Dead threads' stacks never freed (both) | yes |
| ARMv7 data marked executable in the page table | no test failed: `SCTLR.WXN` still forces writable memory non-executable, so the protection held |

## Bugs found and fixed during development

1. A bare ELF got no device tree from the loader; an arm64 `Image` header was added.
2. The first build could use FP/SIMD registers that context switches did not save. The
   kernel is now soft-float on both architectures and FP/SIMD traps.
3. Exited threads leaked their 16 KiB kernel stacks.

## Not verified

Real hardware, cache behaviour (QEMU does not model it), interrupt storms, long-running
stability, memory exhaustion under load, hostile firmware or device trees beyond the
parser tests, and any security review by someone other than the author.
