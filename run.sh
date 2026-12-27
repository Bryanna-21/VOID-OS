#!/usr/bin/env bash
# Boot in QEMU. The same as `cargo xtask qemu`.
#   ./run.sh aarch64|armv7            run the self-test; non-zero exit unless it passes
#   ./run.sh aarch64|armv7 shell      normal boot with a console (Ctrl-C quits)
#   ./run.sh aarch64|armv7 gui        a window with the home screen; click to touch.
#                                     Notes are kept in nebula-disk.img
# Anything after that goes to QEMU.
# Environment: CPUS=4 MEM=1G DISK=path (persistent disk image, created if missing)
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")"
export RUSTC_BOOTSTRAP=1
exec cargo xtask qemu "${@:?usage: ./run.sh aarch64|armv7 [shell|gui] [qemu args]}"
