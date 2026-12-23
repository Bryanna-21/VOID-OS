# Nebula Mobile 0.1.0

A small, self-contained kernel in Rust for **AArch64** and **ARMv7-A**, with no
third-party crates. It boots in QEMU's `virt` machine and tests itself on every boot.

**It does not run on a phone yet, and it cannot replace the Linux kernel in
EXILE-OS-MOBILE.** The shell, apps and Waydroid there need Linux. See "Limits".

## What it does

| Area | Implementation |
|---|---|
| Boot | arm64 `Image` / ARM `zImage` headers, entry from EL2/HYP or EL1/SVC |
| Hardware discovery | Bounded device-tree parser (memory, CPUs, GIC, PSCI) |
| Memory | Bitmap frame allocator; MMU on; kernel code read-only, data non-executable |
| Processes | EL0/PL0 user mode, one address space per process, faulting process is killed |
| Scheduling | Preemptive, strict priority with round-robin, 100 Hz tick, sleep |
| Syscalls | yield, sleep, exit, ticks, write (with pointer validation) |
| Power | `wfi` when idle, PSCI power-off |

## Build and run

Needs Rust 1.85 or newer (tested with 1.97.0) with `rust-src`, `llvm-objcopy`, and QEMU
(`qemu-system-aarch64`, `qemu-system-arm`; tested with 8.2.2).

```sh
rustup component add rust-src
./build.sh              # dist/aarch64/Image and dist/armv7/zImage
cargo test --lib --tests
./run.sh aarch64        # exits non-zero unless the self-test passes
./run.sh armv7
./matrix.sh             # several CPUs, RAM sizes, core counts, hypervisor entry
```

The first build may download the standard library's own dependencies from crates.io.
`build.sh` sets `RUSTC_BOOTSTRAP=1` so that a stable compiler can use `-Zbuild-std`.
Prebuilt images are in `prebuilt/` (checksums in `SHA256SUMS`). If the scripts are not
executable after unzipping, run `chmod +x *.sh`.

## Layout

```
src/{fdt,frame,pt,pt32,sched,uaccess}.rs   portable logic, unit-tested on the host
src/kernel.rs                              boot, threads, processes, traps, syscalls
src/virt.rs                                QEMU virt UART and GICv2
src/arch/a64*, src/arch/a32*               per-architecture entry, MMU, user programs
src/selftest.rs                            on-boot self-test
```

## Syscall ABI (`svc #0`)

| Number | Call | Arguments | Returns |
|---|---|---|---|
| 1 | yield | | |
| 2 | sleep | ticks | |
| 3 | exit | code | does not return |
| 4 | ticks | | ticks since boot |
| 5 | write | pointer, length (1..=128) | length, or all ones if rejected |

Number in `x8` (AArch64) or `r7` (ARMv7); arguments in `x0,x1` / `r0,r1`. On ARMv7 the
return value is 64-bit, in `r0:r1`.

## Limits

- **QEMU `virt` only.** UART address and RAM base (0x40000000) are fixed. GICv2 only; a
  GICv3 machine is refused at boot.
- **No phone drivers:** no display, touch, storage, USB, modem, Wi-Fi, audio or battery.
- **Real hardware needs more boot work:** full D-cache invalidation before enabling
  caches, `reserved-memory` / memreserve handling, and per-SoC CPU bring-up (the Lumia
  735 port in EXILE-OS-MOBILE patches in its own parking protocol for this).
- **One CPU.** Other cores are left off.
- **No** filesystem, IPC, capabilities, heap allocator or program loader. User programs
  are linked into the image and share one read-only code section. At most 7 threads plus
  idle; each process has a 4 KiB stack.
- **Hardening not done:** no kernel stack guard pages, KASLR, ASIDs or speculative
  execution mitigations. On ARMv7 the kernel is not blocked from executing user code
  (which is read-only).
- The kernel has had no independent security review. Its tests were written by the same
  author as the code.

## Next steps toward a real device

Pick one phone with an accessible serial console; take UART, GIC and RAM layout from its
device tree; add GICv3 if it needs it; honour reserved memory; then bring up storage.
