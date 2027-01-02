# Master checklist

The owner's roadmap ("Master execution prompt"), checked against the code on 1 January
2027 and updated on 2 January. **Done** means it works in QEMU and an automated test covers it. Nothing has been run
on physical hardware. Update this file with every batch.

## Phase 1: core

| Item | State | What is there, and what is missing |
|---|---|---|
| Start, run, exit, crash isolation, memory reclaimed | Done | Self-test, screen and soak tests |
| Close a frozen app | Done | Hold HOME. A frozen launcher cannot be closed |
| Real-time clock, time zone, 12/24-hour | Done | PL031 only. The date and time can also be set by hand |
| Clock and calendar app | Done | |
| Persistent settings | Partial | Time zone, clock style, date and time, and the screen lock PIN |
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
| Repository, downloads, dependencies | Partial | EXILE Store reads a catalog and installs from a web server over http; no dependencies, no hosted repository |
| SDK, developer documentation, debugging tools | Partial | `libos`, `cargo xtask pack` and `PACKAGES.md`. Apps must be built inside this repository |

## Phase 3: networking

See `NETWORK.md`. All of this is QEMU's virtual card only; there is no Wi-Fi or modem.

| Item | State | Notes |
|---|---|---|
| virtio-net driver | Done | Emulator only |
| IPv4, ARP, ping | Done | No IPv6, no fragments |
| DHCP | Done | |
| DNS | Partial | A records; covered by host tests, not by an end-to-end test |
| TCP client and sockets | Partial | No listening or UDP sockets for programs other than raw datagrams |
| HTTP | Done | Redirects and chunked replies; replies up to 256 KiB |
| HTTPS/TLS | Missing | `https://` is refused |
| Network manager and settings | Partial | Automatic address, `net` command, Guardian shows it; nothing can be set by hand |

## Phase 4: security and reliability

| Item | State | Notes |
|---|---|---|
| A/B slots, fallback after a failed start | Done | |
| Signed kernel images | Partial | Optional. Older signed images are accepted; the loader itself is unprotected |
| PIN and screen lock | Done | Locks at start-up, on LOCK and on an idle home screen, with delays after wrong PINs. Does not lock over an open app |
| Users, credential store, encryption | Missing | |
| Independent security review | Owner | Needed before any claim of security |
| Unit, system, fuzz-style, disk and boot tests | Done | |
| Soak test | Partial | Apps and forced closing only; not storage or memory pressure |

## Phases 5 to 8

| Item | State | Notes |
|---|---|---|
| Launcher, touch keyboard, fourteen apps | Done | EXILE Launcher with search; every app is a `.vpk` built into the kernel |
| Web browser | Partial | BridgeLine: text and links over http; no images, styles, scripts or https |
| Permissions screen | Partial | Guardian: verify a package, keep an app off the network |
| Windows, switching, notifications, accessibility | Missing | |
| Text editor, terminal, image viewer, media player | Missing | Media also needs audio |
| Disk images, release workflow, checksums, bill of materials | Partial | Not yet run for a real release |
| Installer, first boot, in-system updates, factory reset | Partial | Welcome screen, erase, and updates into the spare boot slot from a file. No installer for a phone, no downloading of updates; erase is not a secure wipe |
| Physical ARM64 board | Hardware | Choose one board with public documentation |
| Wi-Fi, Bluetooth, audio, camera, GPS, USB, battery | Hardware | Power and USB code in `drivers/` is not wired in |
| Calls, SMS, mobile data | Partial | PHONE, MESSAGES and CONTACTS work against a **simulated** AT modem. No sound, no mobile data, no real modem; incoming calls and messages are noticed only while the app is open |
| Product and investor material | Missing | Should claim only what is Done here |
| Company, trademark, privacy policy, terms, contributor terms | Owner | |

## For the owner to check

- The licence is Apache-2.0: anyone may use and sell the code. Decide whether that suits a
  commercial plan before more is published.
- `NOTICE.md` records that the first AArch64 entry code followed a design in EXILE-OS.
- The GitHub Actions results could not be read while this was written.
- Android support so far is a boot-image packer and a phone-details script: see `HARDWARE.md`.
