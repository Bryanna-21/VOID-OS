# Nebula OS (VOID-OS)

A small, self-contained operating system in Rust for **AArch64** and **ARMv7-A**, aiming
at phones from 1 GB of RAM. So far: a kernel, a bootloader, an init process, a recovery shell, a launcher, fourteen apps and basic
networking, with no third-party crates.

**It runs in QEMU's `virt` machine only. It does not run on a phone yet.**

## What exists

| Part | State |
|---|---|
| Kernel | Multi-core, per-process address spaces, ELF user programs, capabilities, IPC, virtio, SD and UFS storage, GICv2/v3, PSCI |
| Filesystems | NebFS as root; FAT32 and ext2 volumes, also in GPT or MBR partitions, under `mnt/` |
| Bootloader | A/B slots with automatic fallback, SHA-256 checks and optional Ed25519 signatures; see `docs/BOOTLOADER.md` |
| Networking | virtio-net, DHCP, DNS, TCP and HTTP in QEMU; see `docs/NETWORK.md` |
| Screen and touch | virtio display and tablet, and a PIN screen lock; see `docs/DISPLAY.md` |
| Userspace | `init`, a serial recovery shell, a launcher with search, and About, Files, Calc, Paint, Notes, Clock, Settings, System, BridgeLine, EXILE Store, Guardian, Phone, Messages and Contacts, all `.vpk` packages, plus installable ones (`docs/PACKAGES.md`) |
| Shipping | Welcome screen, factory reset, updates into the spare boot slot |
| Telephony | Calls and text messages against a simulated modem only; no sound |
| Drivers | PCIe, SD and UFS used by the kernel; touch, power, buses and others tested only in simulation, see `docs/ARCHITECTURE.md` |
| Workflows | Checks and boot tests on every push, nightly matrix, tagged releases |

Not started: drivers proven on phone hardware, HTTPS, Wi-Fi, audio, real modems, power management
and running apps in the background. The plan is in `docs/ROADMAP.md`.

## Build and run

Needs Rust 1.97.0 with `rust-src` (`rust-toolchain.toml` asks rustup for it),
`llvm-objcopy`, Python 3, the disk tools used by the tests (`dosfstools`, `mtools`,
`e2fsprogs`, `fdisk`) and QEMU (`qemu-system-aarch64`, `qemu-system-arm`; tested with
8.2.2). Use Linux or WSL.

```sh
./build.sh                    # dist/<arch>/: kernel image and Boot
./run.sh aarch64              # kernel self-test
./run.sh aarch64 shell        # recovery shell on the console; type help
./run.sh aarch64 gui          # the launcher in a window, shell on the console
scripts/check.sh              # format, lint, host tests; run before pushing
cargo xtask                   # the tool behind the three scripts above; lists its commands
python3 tools/ui-test.py aarch64     # tap the screen automatically
python3 tools/shell-test.py aarch64  # drive init and the shell
python3 tools/lock-test.py aarch64   # the screen lock and its PIN
python3 tools/phone-test.py aarch64  # phone apps (simulated modem), setup, erase
python3 tools/update-test.py aarch64 # in-system updates through the bootloader
tools/boot-test.sh aarch64    # bootloader scenarios
python3 tools/disk-test.py aarch64   # FAT32, ext2 and partitions, on virtio, SD and UFS
./matrix.sh                   # CPUs, RAM sizes, core counts
```

Replace `aarch64` with `armv7` for 32-bit.

To attach an SD card and a UFS disk (the card image size must be a power of two):

```sh
./run.sh aarch64 shell \
  -device sdhci-pci -drive if=none,id=sd,file=card.img,format=raw -device sd-card,drive=sd \
  -device ufs,id=ufs0 -drive if=none,id=u0,file=ufs.img,format=raw -device ufs-lu,drive=u0,bus=ufs0
```

For `armv7` add `-machine highmem=off`.

Cargo builds for bare metal by default (`.cargo/config.toml`), so name your own machine to
run the unit tests by hand: `cargo test --target x86_64-unknown-linux-gnu`.

## Layout

```
kernel/      the kernel; see docs/ARCHITECTURE.md
userspace/   libos, init, shell, launcher and apps
fs/          filesystems
drivers/     device drivers: buses, storage, display, input, power, network
boot/        Nebula Boot, one board file per hardware target
tools/       xtask (build tool), boot disk tool and QEMU tests
scripts/     local and CI checks
docs/        architecture, porting, screen, bootloader, roadmap
.github/     workflows
```

The syscall numbers are in `kernel/src/syscall/abi.rs`.

## Workflows

| File | Runs | Does |
|---|---|---|
| `ci.yml` | every push and pull request | build, clippy, unit tests, then boot, shell, screen and bootloader tests on both processors |
| `nightly.yml` | 03:17 Nairobi, or by hand; default branch only | the full QEMU matrix |
| `release.yml` | on a `v*` tag | the same tests, then publishes images, bootable `.img` disks and a source `.zip` |

The `.img` disks hold the kernel in slot A. In QEMU they are started by the matching
`nebula-boot-<arch>` file, as shown in `docs/BOOTLOADER.md`; they are not images for a
phone.
