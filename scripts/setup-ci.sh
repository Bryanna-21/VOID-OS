#!/usr/bin/env bash
# Install the pinned toolchain and tools on an Ubuntu CI runner.
set -euo pipefail
TOOLCHAIN=1.97.0
sudo apt-get update -qq
sudo apt-get install -y -qq qemu-system-arm llvm dosfstools mtools e2fsprogs fdisk
rustup toolchain install "$TOOLCHAIN" --profile minimal --component rust-src,clippy,rustfmt
rustup default "$TOOLCHAIN"
