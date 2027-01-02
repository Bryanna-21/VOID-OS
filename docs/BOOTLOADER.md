# Nebula Boot

A small second-stage loader. Firmware, an earlier vendor loader or QEMU starts it exactly
as it would start a kernel; it verifies the Nebula kernel in one of two slots and hands
over with the same device tree.

It does **not** replace the chip's boot ROM or a phone's first-stage loader.

## What it does

1. Moves itself to 0x50000000 and reads the device tree.
2. Finds the disk with the Nebula boot superblock.
3. Picks the highest-priority usable slot and records the attempt on disk.
4. Checks the image's signature (if built with a key) and its SHA-256. A slot that fails
   is disabled.
5. Jumps to the kernel with the MMU off.

The kernel marks the slot good once it has started. An update that never gets that far is
tried three times, then the previous slot is used again.

## Use

```sh
./build.sh
cargo xtask mkimg aarch64 --out boot.img      # new disk, the built kernel in slot A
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

`cargo xtask package-zip` puts the kernels, loaders and a new boot disk for each processor
into `dist/nebula.zip`.

## Updating from inside the system

Make an update file and put it on a disk the phone can read, as `update.void` (on the first
FAT32 or ext2 disk, or in `home/`):

```sh
python3 tools/mkboot.py pack update.void --arch aarch64 dist/aarch64/Image   # --key to sign
```

Then SETTINGS, UPDATE OR ERASE, INSTALL UPDATE, or `update` in the shell, and restart. The
file is written to the slot that is not running. The running slot must have started
successfully before, and stays as the fallback. `tools/update-test.py` covers this.

## Signed images

```sh
python3 tools/mkboot.py keygen ~/nebula-key.pem      # once; back it up, never commit it
NEBULA_BOOT_PUBKEY=$(python3 tools/mkboot.py pubkey ~/nebula-key.pem) ./build.sh
cargo xtask mkimg aarch64 --key ~/nebula-key.pem --out boot.img
```

A loader built this way starts only images signed with that key. Losing the key means
building and installing a new loader. Release builds use the repository variable
`NEBULA_BOOT_PUBKEY` if it is set; they then ship no disk images, because signing those would
need the private key.

## Source

| File | Holds |
|---|---|
| `boot/src/entry.S` | the first instructions and the hand-over, both processors |
| `boot/src/main.rs` | what makes it a bare-metal program |
| `boot/src/lib.rs` | choosing, checking and starting a slot |
| `boot/src/dtb.rs` | reading the device tree and refusing to load over it or reserved memory |
| `boot/src/board/virt.rs` | everything specific to the machine |
| `boot/linker.ld` | where it sits in memory |

## Supporting another chip

The slot logic, image format and hashing are independent of hardware. A board file like
`boot/src/board/virt.rs` provides the kernel load address, console, disk and power-off. A
new board also needs its own link address and the kernel ported to match. Only `virt`
exists today.

## Limits

- **No key, no authenticity.** A loader built without a key only detects damage.
- A signed loader still accepts **older** images signed with the same key (no rollback
  protection), and it is only as trustworthy as whatever starts it: nothing here protects
  the loader itself from being replaced.
- The Ed25519 code is our own port of TweetNaCl. It agrees with OpenSSL and the
  Wycheproof vectors, but nobody else has reviewed it.
- A kernel that was marked good and later starts hanging is not rolled back.
- A hang does not reset itself; there is no watchdog, so the next attempt needs a restart.
- QEMU `virt` only. Not tested on hardware; no cache maintenance for device DMA.
