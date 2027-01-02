# Architecture

## Pieces

| Directory | Runs where | What it is |
|---|---|---|
| `kernel/` | EL1 (PL1 on ARMv7) | the kernel |
| `userspace/` | EL0 (PL0) | `libos`, `init`, `shell`, `launcher` and the apps |
| `boot/` | before the kernel | Nebula Boot, see `BOOTLOADER.md` |
| `fs/` | in the kernel, and in host tests | VFS, block cache, NebFS, FAT32, ext2 |
| `tools/xtask/` | on the development machine | builds, checks, runs and packages: `cargo xtask` |
| `drivers/` | in the kernel, and in host tests | hardware drivers behind a small register and delay interface; see below |

`kernel/src` is one package with two targets. The library (`lib.rs`) is the logic that
needs no hardware, so it is unit-tested on the development machine. The binary (`main.rs`)
is everything that does. The library's files sit next to the binary's files of the same
subsystem.

| Subsystem | Portable (library) | Hardware side (binary) |
|---|---|---|
| Memory | `mm/frame.rs`, `mm/heap.rs`, `mm/pt.rs`, `mm/pt32.rs` | `mm/mod.rs`, `mm/vmm.rs` |
| Scheduling | `sched/task.rs` | `sched/mod.rs`, `sched/cpu.rs`, `sched/sync.rs` |
| Programs | `loader/elf.rs` | `loader/mod.rs` |
| IPC | `ipc/cap.rs`, `ipc/queue.rs` | |
| System calls | `syscall/abi.rs`, `error.rs` | `syscall/mod.rs`, `table.rs`, `handlers.rs` |
| Files | the `fs/` crate | `fs/storage.rs` |
| Processor | | `arch/aarch64/`, `arch/armv7/` |
| Devices | | `drivers/`, `console.rs` |

The virtio drivers still live inside the kernel.

## The drivers crate

A driver reaches its chip only through the traits in `drivers/src/lib.rs` (`Registers`,
`Delay`) and the bus traits (`I2c`, `Spi`, `SdioHost`), so the same code runs on the
development machine against a simulated chip.

| Driver | Used by the kernel | Tested against |
|---|---|---|
| PCIe enumeration (`bus/pcie.rs`) | yes | QEMU, and a simulated bus |
| SD host, SDHCI (`storage/sdhci.rs`) | yes | QEMU (SD cards), and a simulated controller (also eMMC) |
| UFS (`storage/ufs.rs`) | yes | QEMU |
| I2C, SPI, SDIO | no | simulated chips only |
| Goodix and FocalTech touch, MAX1704x battery, AXP209 power chip | no | simulated chips only |
| Framebuffer, MIPI DSI commands | no | host tests only |
| Ethernet and 802.11 frames, modem AT commands | no | host tests only |

The rows marked "no" have never run against real hardware or an emulated device. Treat them
as unproven. There is no MIPI DSI host controller driver and no Wi-Fi chip driver.

`kernel/src/drivers/pci.rs` finds the PCIe bridge in the device tree, scans it and hands
SD and UFS disks to `fs/storage.rs`. Both drivers poll, and move one block per command.

## Files and disks

The root filesystem is NebFS. It is taken from the first disk that already holds it, else
the first blank virtio disk is formatted, else it is kept in memory. A disk counts as
blank only if its first 68 KiB are zero. SD cards and UFS disks are never formatted.

Each call that changes a file flushes its disk before returning.

FAT32 and ext2 volumes, on a whole disk or in GPT or MBR partitions, appear as
`mnt/disk1/`, `mnt/disk2/` and so on. Disks holding anything else are never written.
Numbers follow the order in which the machine presents the disks.

## Boot

1. `arch/*/boot.S` drops to the kernel's privilege level and calls `kmain` (`main.rs`).
2. `kmain` reads the device tree, turns the MMU on, sets up frames and the heap, the
   interrupt controller and timer, the screen, and the filesystem.
3. If an erase was asked for (`sys/erase`), it removes every file on the root filesystem.
   It installs the programs built into the kernel image as `sys/<name>` (apps as
   `sys/pkg/<name>`) and starts
   `sys/init` with two handles: the filesystem (0) and the screen (1, if there is one).
4. It starts the other CPUs. Each CPU's boot context becomes its idle thread.

## Userspace

`init` checks that the system programs are on the root filesystem. It starts the recovery
shell on the serial port and, if there is a screen, the launcher. It restarts either one if
it stops, up to five times. It watches one program at a time: the launcher first, and the
shell only after giving up on the launcher.

The launcher starts each app as its own process and gives it only what it needs.

## Permissions

Each program has a 64 KiB stack.

A program can name a kernel object only through its own handle table. Each handle carries
rights (read, write, grant), which can be reduced when passed on and never added. A new
process gets at most one handle from `spawn`; more are sent to it as messages (`launch` and
`grants` in `libos`).

## System calls

`svc #0`, numbers and errors in `kernel/src/syscall/abi.rs`, which `libos` compiles from
the same file. `syscall/table.rs` maps each number to a function in `handlers.rs`. Handlers
return `KernelError` (`error.rs`), which becomes a negative number at the boundary.

`WAIT` can return at once while the child is still running, `KILL` stops a child and all it
started, and `HELD` tells the launcher how long a finger has rested on HOME. A killed
program is marked and ends on its way out of the kernel, never from outside.

## Files

`RENAME` works within one volume; `libos` copies and then removes to move between volumes.
It never replaces an existing file, and open handles follow the file. Folders cannot be
renamed. `MKDIR` works on FAT32 and ext2.

The kernel refuses to write, create, rename or remove anything under `sys/`, where the
system programs live, whatever rights the caller holds.

On FAT32 the new name is written before the old one is removed, so power loss in between can
leave both names pointing at the same data. Run `fsck` before changing either.

## Time

The kernel reads UTC from the PL031 named in the device tree. `TIME` returns it with the
time zone and clock style; `SET_CLOCK` changes those two and needs the launcher's right on
the display. Ticks still measure how long things take, never the date. The launcher keeps
the choices in `home/settings` and applies them at start and after each app.

## Services, processes and power

`init` watches the shell and the launcher together. One that stops is started again after a
second, and abandoned after five stops; a minute of running clears the count.

`PROCESS` (list running programs) and `POWER` (restart, power off) need a handle carrying
`SYSTEM`. The kernel gives it to `init`, which passes it to the shell and the launcher; the
launcher passes it only to the SYSTEM app. Restart and power off flush the disk first and
use PSCI. Running programs are not asked to save.

The log is read, trimmed and rewritten by whoever adds to it, so two programs logging at
the same instant can lose a line.

## Screen lock

`LOCK` needs the `LOCK` right. The kernel gives it to `init`, which passes it to the shell
and the launcher; the launcher passes it only to SETTINGS. Removing a PIN without knowing
it is accepted only through the filesystem handle, which only the shell gets. The rules and
the record are in `kernel/src/pinlock.rs` (host-tested), the file in `screenlock.rs`. A try
is counted on disk before it is judged. The kernel refuses to open `sys/lock` at all.

## Packages

`INSTALL` and `UNINSTALL` need the `SYSTEM` right. The format is in `kernel/src/package.rs`,
shared with `libos` and `xtask`; the checks are in `kernel/src/apps.rs`. See `PACKAGES.md`.

## Errors and crashes

A faulting program is stopped and the rest carries on. Kernel code returns errors instead
of panicking. If the kernel cannot continue, it prints why on the serial port, shows the
recent messages on a red screen for five seconds, and powers off.

## Concurrency

One big kernel lock covers scheduler, process, memory, device and filesystem state. The
heap and console have their own spinlocks. There are no sleeping mutexes: nothing needs one
yet.

## Limits

- QEMU `virt` only.
- SD and UFS disks are found only on the PCIe bus, at boot. A phone's controllers are
  wired directly to its chip and need their own setup.
- 32-bit ARM reaches PCIe only with `-machine highmem=off`.
- DMA assumes the bus keeps the caches coherent, as QEMU's does.
- A path is at most 56 bytes, including `mnt/diskN/`. Longer files exist but cannot be named.
- ext4 and journals that need replay are refused. ext2 files written here stop at 2 GiB.
- Extended (logical) MBR partitions and symbolic links are not followed.
- The time comes from a PL031 clock; one set by hand is kept as a difference from it.
  Without a clock, changed files are dated 1 January 2026.
- Listing a volume with thousands of files is slow.
- No filesystem here has a journal. Power loss while writing can leave a volume needing
  `fsck`.
- At most 4096 different files can be opened between boots unless some are removed.
- A frozen launcher cannot be closed; only its parent may stop a program, and `init` only
  waits for it.
- The shell reads the serial port by polling.
- The heap is our own; the project uses no third-party crates.
- No x86_64 build.
