# Roadmap

The order is the owner's. The state of every item is in [CHECKLIST.md](CHECKLIST.md).

![What is left](whats-left.svg)

| Phase | Work |
|---|---|
| 1. Core | Processes, services, settings, clock, file operations, basic power |
| 2. Applications | Packages, install and remove, permissions, SDK |
| 3. Networking | virtio-net, IPv4, DHCP, DNS, TCP, UDP, sockets, HTTP, TLS |
| 4. Security and reliability | Enforced secure boot, sign-in, data protection, recovery |
| 5. Experience | Desktop, essential apps, accessibility |
| 6. Release | Installer, updates, reproducible releases |
| 7. Hardware | One Android phone with an unlockable bootloader |
| 8. Commercial | Security review, documentation, demonstration, company |

This is many months of work. It is delivered in batches, each tested before the next.

## Next batches

1. The first Android phone: see `HARDWARE.md`. (Phone apps and shipping are done in QEMU.)
2. Switching between apps, and noticing calls and messages while another app is open.
3. Storage that survives a power cut.
4. HTTPS (TLS).

A QEMU-only release is an experimental emulator system, not a phone OS.
