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
| 7. Hardware | One ARM64 board |
| 8. Commercial | Security review, documentation, demonstration, company |

This is many months of work. It is delivered in batches, each tested before the next.

## Next batches

1. Packages: install an app without rebuilding the OS.
2. Networking: virtio-net, IPv4, DHCP, DNS, TCP and UDP.
3. Switching between apps, and a screen lock with a PIN.

A QEMU-only release is an experimental emulator system, not a phone OS.
