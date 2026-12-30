# Master checklist

The owner's roadmap ("Master execution prompt"), checked against the code on 29 December
2026. **Done** means it works in QEMU and an automated test covers it. Nothing has been run
on physical hardware. Update this file with every batch.

## Phase 1: core

| Item | State | What is there, and what is missing |
|---|---|---|
| Start, run, exit, crash isolation, memory reclaimed | Done | Self-test, screen and soak tests |
| Close a frozen app | Done | Hold HOME. A frozen launcher cannot be closed |
| Real-time clock, time zone, 12/24-hour | Done | PL031 only. The date and time can also be set by hand |
| Clock and calendar app | Done | |
| Persistent settings | Partial | Time zone, clock style, and date and time |
| File operations | Partial | Create, read, write, delete, rename, move, copy; folders on FAT32 and ext2. NebFS has no empty folders, and folders cannot be renamed, moved or copied |
| Background apps, switching | Missing | One app at a time |
| Process monitor | Done | SYSTEM app and `ps`: memory and processor time, behind its own permission. It cannot stop programs |
| Priorities, resource limits | Partial | A fixed memory quota and priority per program; neither can be changed |
| Service management | Partial | `init` watches the shell and the launcher and restarts them; the services are built in |
| System log | Partial | `home/system.log`: boots and programs that ended badly; 2 KB, not tamper-proof |
| Power management | Partial | Restart and power off. No sleep, battery or processor speed control |

## Storage

| Item | State | Notes |
|---|---|---|
| NebFS, FAT32, ext2, GPT, MBR; virtio, SD, UFS | Done | Emulator only |
| File dates | Done | FAT32 and ext2 |
| System programs write-protected | Done | No program can write, rename or delete anything under `sys/` |
| Journaling, crash recovery, repair | Missing | Power loss can need `fsck` on a PC |
| Paths over 56 bytes, symbolic links, large directories | Missing | |
| Removing storage while running, capacity report, encryption | Missing | |

## Phase 2: applications

| Item | State | Notes |
|---|---|---|
| Capabilities: apps get only what they are handed | Done | A package lists what it needs and the user accepts or cancels; permissions cannot be changed one by one |
| Package format, install, update, remove | Done | `.vpk`, four at most; see `PACKAGES.md` |
| Package signing | Partial | Enforced when the kernel is built with a key; off by default |
| Repository, downloads, dependencies | Missing | Needs networking |
| SDK, developer documentation, debugging tools | Partial | `libos`, `cargo xtask pack` and `PACKAGES.md`. Apps must be built inside this repository |

## Phase 3: networking

Everything is **missing**. `drivers/src/net` holds host-tested protocol code (Wi-Fi scan
and association formats, modem commands) that the kernel does not use. It is not network
support.

## Phase 4: security and reliability

| Item | State | Notes |
|---|---|---|
| A/B slots, fallback after a failed start | Done | |
| Signed kernel images | Partial | Optional. Older signed images are accepted; the loader itself is unprotected |
| PIN, screen lock, users, credential store, encryption | Missing | |
| Independent security review | Owner | Needed before any claim of security |
| Unit, system, fuzz-style, disk and boot tests | Done | |
| Soak test | Partial | Apps and forced closing only; not storage or memory pressure |

## Phases 5 to 8

| Item | State | Notes |
|---|---|---|
| Launcher, touch keyboard, eight apps | Done | |
| Windows, switching, notifications, accessibility | Missing | |
| Text editor, terminal, image viewer, media player | Missing | Media also needs audio |
| Disk images, release workflow, checksums, bill of materials | Partial | Not yet run for a real release |
| Installer, first boot, in-system updates, factory reset | Missing | |
| Physical ARM64 board | Hardware | Choose one board with public documentation |
| Wi-Fi, Bluetooth, audio, camera, GPS, USB, battery | Hardware | Power and USB code in `drivers/` is not wired in |
| Calls, SMS, mobile data | Hardware | Needs a modem and its maker's interfaces |
| Product and investor material | Missing | Should claim only what is Done here |
| Company, trademark, privacy policy, terms, contributor terms | Owner | |

## For the owner to check

- The licence is Apache-2.0: anyone may use and sell the code. Decide whether that suits a
  commercial plan before more is published.
- `NOTICE.md` records that the first AArch64 entry code followed a design in EXILE-OS.
- The GitHub Actions results could not be read while this was written.
