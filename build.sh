#!/usr/bin/env bash
# Usage: ./build.sh [aarch64|armv7|all]   (default: all)
# Needs rustc >= 1.91 (for `--target host-tuple`) with the standard library sources (rustup component add rust-src)
# and llvm-objcopy. No precompiled cross target is needed.
# The work is done by tools/xtask; this is the same as `cargo xtask build`.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")"
export RUSTC_BOOTSTRAP=1
exec cargo xtask build "$@"
