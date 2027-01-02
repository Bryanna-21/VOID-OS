# Security

VOID OS is experimental and has had no independent security review. Do not rely on it to
protect anything. Known weaknesses are listed in `docs/CHECKLIST.md`, `docs/BOOTLOADER.md`
and `docs/ARCHITECTURE.md`.

Network traffic is not encrypted: there is no TLS.

The screen lock stops use of the touch screen. It does not encrypt files: anyone with the
disk or the serial console can read them, remove the PIN, or guess a short one from its
stored hash.

Factory reset overwrites and removes files on the system's own disk. It is not a secure
wipe: flash storage can keep old copies, and other mounted disks are not touched.

Updates installed from inside the system are checked for damage, and for the maker's
signature only when the kernel was built with `NEBULA_BOOT_PUBKEY`. Older signed images are
accepted.

Calls and messages have only been run against a simulated modem.

## Reporting a vulnerability

Report it privately through the repository's **Security** tab, "Report a vulnerability".
Please do not open a public issue. Say what you did, what happened and which commit.

## Supported versions

Only the newest commit of the default branch gets fixes.
