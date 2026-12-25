# Provenance

Nebula Mobile is a new, self-contained kernel written for EXILE-OS-MOBILE, under Apache-2.0.

`kernel/src/ed25519.rs` is a port of the public-domain TweetNaCl verification code.
`kernel/tests/data/ed25519.txt` includes vectors from Project Wycheproof (C2SP, Apache-2.0).

Its starting point was the small AArch64 entry stub in EXILE-OS
(`Nebula-Kernel/Source/EUK/src/arch/aarch64/`, Apache-2.0): the EL2 to EL1 drop and the
PL011 console follow that design. The rest was written fresh. It is **not** a port of the
EUK or OMNI subsystems in EXILE-OS (capabilities, IPC, Guardian, native services and so on
are not included).
