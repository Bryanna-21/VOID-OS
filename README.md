# Nebula OS (VOID-OS)

A small, self-contained operating system in Rust for **AArch64** and **ARMv7-A**, aiming
at phones from 1 GB of RAM. So far: a kernel, a bootloader, a launcher and five apps, with no
third-party crates.

**It runs in QEMU's `virt` machine only. It does not run on a phone yet.**

## What exists

| Part | State |
|---|---|
| Kernel | Multi-core, per-process address spaces, ELF user programs, capabilities, IPC, NebFS on virtio storage, GICv2/v3, PSCI |
| Bootloader | A/B slots with automatic fallback, SHA-256 checks and optional Ed25519 signatures; see `docs/BOOTLOADER.md` |
| Screen and touch | virtio display and tablet; see `docs/DISPLAY.md` |
| Userland | Launcher, on-screen keyboard, and About, Files, Calc, Paint and Notes, each its own process |
| Workflows | Checks and boot tests on every push, nightly matrix, tagged releases |

Not started: drivers for phone hardware, networking, audio, telephony, power management,
installing apps and running them in the background. The plan is in `docs/ROADMAP.md`.

## Build and run

Needs Rust (tested with 1.97.0) with `rust-src`, `llvm-objcopy`, Python 3 and QEMU
(`qemu-system-aarch64`, `qemu-system-arm`; tested with 8.2.2). Use Linux or WSL.

```sh
rustup component add rust-src clippy rustfmt
./build.sh                    # dist/<arch>/: kernel image and Boot
./run.sh aarch64              # kernel self-test
./run.sh aarch64 shell        # interactive console
./run.sh aarch64 gui          # the launcher in a window
python3 tools/ui-test.py aarch64   # tap the screen automatically
tools/boot-test.sh aarch64    # bootloader scenarios
./matrix.sh                   # CPUs, RAM sizes, core counts
scripts/check.sh              # format, lint, host tests; run before pushing
```

Replace `aarch64` with `armv7` for 32-bit.

## Layout

```
src/        kernel; portable logic is unit-tested on the host, src/arch holds per-CPU code
user/       user runtime and programs
boot/       Nebula Boot, one board file per hardware target
tools/      boot disk tool and bootloader tests
scripts/    local and CI checks
tests/      host tests
.github/    workflows
```

The syscall numbers are in `src/abi.rs`.

## Workflows

| File | Runs | Does |
|---|---|---|
| `ci.yml` | every push and pull request | checks, kernel self-test, bootloader tests, uploads images |
| `nightly.yml` | 03:17 Nairobi, or by hand; default branch only | the full QEMU matrix |
| `release.yml` | on a `v*` tag | checks and tests, then publishes a GitHub release |

A new crate is picked up by `scripts/check.sh` once it has a `Cargo.toml`. A new component
needs its build step in `build.sh` and its test in `ci.yml` and `release.yml`.
