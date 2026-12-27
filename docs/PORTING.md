# Porting to new hardware

Nothing here has run on a physical device. This is the list of what a port must supply,
and where today's code assumes QEMU's `virt` machine.

## Before starting

A phone is portable only if its bootloader can be unlocked, and much easier if its chip is
publicly documented and you can get at a serial port. Check all three for the exact model.
Unlocking usually erases the phone and can void the warranty, and a wrong image can leave
it unable to start.

## What assumes `virt`

| Assumption | Where |
|---|---|
| RAM starts at `0x40000000`; devices are below it | `kernel/src/arch/mod.rs`, `arch/*/mmu.rs` |
| Kernel load address | `kernel/linker-a64.ld`, `linker-a32.ld` |
| PL011 serial port | `kernel/src/console.rs` |
| GICv2 or GICv3 interrupt controller, ARM generic timer on PPI 30 | `arch/gic_mmio.rs`, `arch/*/gic.rs` |
| Extra CPUs are started with PSCI | `arch/*/psci.rs` |
| virtio screen, touch and disk | `kernel/src/drivers/` |
| Loader's disk, console, load address and RAM | `boot/src/board/virt.rs` |
| Loader's own address | `boot/linker.ld` |

## Order of work

1. **Serial output.** Set the load address, make `console.rs` drive the board's UART, and
   get the first boot line.
2. **Memory and interrupts.** Check the device tree parses, the MMU turns on and the timer
   ticks. Run the self-test (boot argument `selftest`).
3. **Other CPUs.**
4. **Storage** driver (SD/MMC or UFS), so files survive a restart.
5. **Screen**, starting with a framebuffer the vendor bootloader already set up.
6. **Touch**, over I2C.
7. **Loader** board file.

Power management, Wi-Fi, the modem, audio and cameras come after all of this, and several
depend on firmware the maker does not publish.

## What should not need changes

The portable library (scheduler, frames, heap, page-table encoding, ELF loader,
capabilities, IPC, filesystem, device tree parser) and everything in `userspace/`.
