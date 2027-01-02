# Android phones

**VOID OS does not run on any phone.** The kernel has drivers for QEMU's `virt` machine
only. What exists is preparation.

## What is here

| Tool | Does |
|---|---|
| `tools/phone-info.sh` | Reads (never changes) a connected phone's model, chip, bootloader state, memory and screen size with `adb` |
| `tools/android-image.py` | Reads and packs Android boot images, header versions 0 and 2; `--like` copies addresses from the phone's own image. Versions 3 and 4 are not written yet |

## What is needed for the first phone

1. The output of `tools/phone-info.sh`.
2. A bootloader that can be unlocked (`ro.oem_unlock_supported=1`). **Unlocking usually
   erases the phone**, and some makers never allow it.
3. The phone's stock `boot.img` for its exact software version, which also is the way back.
4. Public Linux sources or a device tree for its chip, to learn where its parts are.

## What has to be written for it

In this order, each provable before the next: start-up and a serial or screen message at the
phone's memory addresses, interrupt controller and timer, framebuffer, storage, touch, then
USB, power, audio, modem, Wi-Fi. Android phones do not share these: work for one chip often
does not carry to another. Wi-Fi, Bluetooth, modem and camera usually need the maker's
closed firmware and may not be possible.

Try only on a phone you can afford to lose. Start images with `fastboot boot`, where the
phone supports it, rather than writing them to a partition.
