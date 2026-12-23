#!/usr/bin/env bash
# Usage: ./build.sh [aarch64|armv7|all]   (default: all)
# Needs rustc >= 1.88 with the standard library sources (rustup component add rust-src)
# and llvm-objcopy. No precompiled cross target is needed.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")"
export RUSTC_BOOTSTRAP=1
OBJCOPY="${OBJCOPY:-$(command -v llvm-objcopy || command -v llvm-objcopy-18 || true)}"
[[ -n "$OBJCOPY" ]] || { echo "need llvm-objcopy (or set OBJCOPY)" >&2; exit 2; }
STD=(-Zbuild-std-features=compiler-builtins-mem)

build() { # name target image
  # 1. user programs, which the kernel embeds
  cargo build --release --manifest-path user/Cargo.toml --target-dir target/user \
    --target "$2" -Zbuild-std=core,compiler_builtins "${STD[@]}"
  mkdir -p "dist/$1/user"
  for p in init probe; do
    "$OBJCOPY" --strip-all "target/user/$2/release/$p" "dist/$1/user/$p.elf"
  done
  # 2. the kernel
  cargo build --release --bin nebula-mobile --target "$2" \
    -Zbuild-std=core,alloc,compiler_builtins "${STD[@]}"
  cp "target/$2/release/nebula-mobile" "dist/$1/nebula-mobile.elf"
  "$OBJCOPY" -O binary "dist/$1/nebula-mobile.elf" "dist/$1/$3"
  echo "built dist/$1/$3"
}

case "${1:-all}" in
  aarch64) build aarch64 aarch64-unknown-none-softfloat Image ;;
  armv7)   build armv7 armv7a-none-eabi zImage ;;
  all)     "$0" aarch64; "$0" armv7 ;;
  *) echo "usage: $0 [aarch64|armv7|all]" >&2; exit 2 ;;
esac
