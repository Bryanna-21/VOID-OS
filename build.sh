#!/usr/bin/env bash
# Usage: ./build.sh [aarch64|armv7|all]   (default: all)
# Needs rustc >= 1.88 with the standard library sources (rustup component add rust-src)
# and llvm-objcopy. No precompiled cross target is needed.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")"
export RUSTC_BOOTSTRAP=1
OBJCOPY="${OBJCOPY:-$(command -v llvm-objcopy || command -v llvm-objcopy-18 || true)}"
# rustup's llvm-tools component (see rust-toolchain.toml) provides it too.
[[ -n "$OBJCOPY" ]] || OBJCOPY="$(find "$(rustc --print sysroot)/lib/rustlib" -name llvm-objcopy -type f 2>/dev/null | head -n 1)"
[[ -n "$OBJCOPY" ]] || { echo "need llvm-objcopy (or set OBJCOPY)" >&2; exit 2; }
STD=(-Zbuild-std-features=compiler-builtins-mem)

build() { # name target image
  # 1. user programs, which the kernel embeds
  cargo build --release --manifest-path userspace/Cargo.toml --workspace \
    --target-dir target/user --target "$2" -Zbuild-std=core,compiler_builtins "${STD[@]}"
  mkdir -p "dist/$1/user"
  for p in init shell launcher selftest probe about files calc paint notes; do
    "$OBJCOPY" --strip-all "target/user/$2/release/$p" "dist/$1/user/$p.elf"
  done
  # 2. the kernel
  cargo build --release -p nebula-mobile --bin nebula-mobile --target "$2" \
    -Zbuild-std=core,alloc,compiler_builtins "${STD[@]}"
  cp "target/$2/release/nebula-mobile" "dist/$1/nebula-mobile.elf"
  "$OBJCOPY" -O binary "dist/$1/nebula-mobile.elf" "dist/$1/$3"
  # 3. the bootloader
  cargo build --release --manifest-path boot/Cargo.toml --target-dir target/boot \
    --target "$2" -Zbuild-std=core,compiler_builtins "${STD[@]}"
  "$OBJCOPY" -O binary "target/boot/$2/release/nebula-boot" "dist/$1/Boot"
  echo "built dist/$1/$3 and dist/$1/Boot"
}

a64() { build aarch64 aarch64-unknown-none-softfloat Image; }
a32() { build armv7 armv7a-none-eabi zImage; }
case "${1:-all}" in
  aarch64) a64 ;;
  armv7)   a32 ;;
  all)     a64; a32 ;;
  *) echo "usage: $0 [aarch64|armv7|all]" >&2; exit 2 ;;
esac
