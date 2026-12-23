# Nebula Boot

A small second-stage loader. Firmware, an earlier vendor loader or QEMU starts it exactly
as it would start a kernel; it verifies the Nebula kernel in one of two slots and hands
over with the same device tree.

It does **not** replace the chip's boot ROM or a phone's first-stage loader.

## What it does

1. Moves itself to 0x50000000 and reads the device tree.
2. Finds the disk with the Nebula boot superblock.
3. Picks the highest-priority usable slot and records the attempt on disk.
4. Loads the image and checks its SHA-256. A damaged slot is disabled.
5. Jumps to the kernel with the MMU off.

The kernel marks the slot good once it has started. An update that never gets that far is
tried three times, then the previous slot is used again.

## Use

```sh
./build.sh
python3 tools/mkboot.py create boot.img --arch aarch64 dist/aarch64/Image
python3 tools/mkboot.py update boot.img --arch aarch64 dist/aarch64/Image   # later
python3 tools/mkboot.py status boot.img
tools/boot-test.sh aarch64      # all the scenarios, automatically
```

```sh
qemu-system-aarch64 -machine virt,gic-version=2 -cpu cortex-a53 -m 1G -smp 4 -nographic \
  -global virtio-mmio.force-legacy=false \
  -drive file=boot.img,format=raw,if=none,id=b0 -device virtio-blk-device,drive=b0 \
  -kernel dist/aarch64/Boot
```

## Supporting another chip

The slot logic, image format and hashing are independent of hardware. A board file like
`boot/src/board/virt.rs` provides the kernel load address, console, disk and power-off. A
new board also needs its own link address and the kernel ported to match. Only `virt`
exists today.

## Limits

- **Integrity, not authenticity.** SHA-256 catches damage, not a deliberate replacement:
  anyone who can write the disk can write a matching hash. Signatures are not implemented.
- A kernel that was marked good and later starts hanging is not rolled back.
- A hang does not reset itself; there is no watchdog, so the next attempt needs a restart.
- QEMU `virt` only. Not tested on hardware; no cache maintenance for device DMA.
