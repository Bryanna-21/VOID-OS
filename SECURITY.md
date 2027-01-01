# Security

VOID OS is experimental and has had no independent security review. Do not rely on it to
protect anything. Known weaknesses are listed in `docs/CHECKLIST.md`, `docs/BOOTLOADER.md`
and `docs/ARCHITECTURE.md`.

Network traffic is not encrypted: there is no TLS.

The screen lock stops use of the touch screen. It does not encrypt files: anyone with the
disk or the serial console can read them, remove the PIN, or guess a short one from its
stored hash.

## Reporting a vulnerability

Report it privately through the repository's **Security** tab, "Report a vulnerability".
Please do not open a public issue. Say what you did, what happened and which commit.

## Supported versions

Only the newest commit of the default branch gets fixes.
