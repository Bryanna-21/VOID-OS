# Roadmap to 31 January 2027

**Target: a complete, usable OS in the emulator.** Not a finished phone OS; see below.

## Done

- Kernel for AArch64 and ARMv7-A
- Bootloader with A/B slots and signed images
- Screen and touch, launcher, keyboard, five apps in separate processes
- `init` and a serial recovery shell; kernel and userspace split into their own trees
- Automated tests and release workflows
- Filesystems in their own crate: NebFS, FAT32 and ext2, with GPT and MBR partitions
- A drivers crate; PCIe, SD and UFS storage work in the emulator
- `cargo xtask`: one tool to build, check, run and package

## Plan

The dates are targets, not promises. A week that slips pushes out the last items.

| By | Work | Done when |
|---|---|---|
| 3 Jan | Stop a frozen app; lower case, shift and scrolling | A deliberately hung app can be closed |
| 10 Jan | Settings, several notes, file rename and delete, date and time | Each survives a reboot |
| 17 Jan | Install apps from disk as packages, with stated permissions | An app is added without rebuilding the OS |
| 24 Jan | Networking on virtio-net: addresses, name lookup, TCP | An app fetches a page over plain HTTP |
| 31 Jan | Lock screen with PIN, fixes, tagged release | All tests pass on a release image |

Networking is the largest and riskiest item. HTTPS is not included.

## Not by 31 January

- Running on a real phone. Each model needs drivers for its own chip, screen, touch panel
  and storage, and a bootloader that can be unlocked.
- Calls, SMS and mobile data. They depend on the maker's closed modem firmware and interfaces.
- Wi-Fi, Bluetooth, camera, audio, GPU acceleration, battery and power management.
- A browser, or running Android apps.

After January, the sensible first hardware step is one board or phone with public
documentation, starting with serial output, then the screen.
