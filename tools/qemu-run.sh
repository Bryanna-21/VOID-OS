#!/usr/bin/env bash
# `cargo run` helper: turn the kernel ELF into the image format QEMU expects, then boot it
# with a console. Usage: tools/qemu-run.sh aarch64|armv7 <kernel.elf> [qemu args]
set -euo pipefail
arch="$1"; elf="$2"; shift 2
objcopy="${OBJCOPY:-$(command -v llvm-objcopy || command -v llvm-objcopy-18 ||
  find "$(rustc --print sysroot)" -name llvm-objcopy -type f | head -n1)}"
case "$arch" in
  aarch64) q=(qemu-system-aarch64 -cpu cortex-a53) ;;
  armv7)   q=(qemu-system-arm -cpu cortex-a7) ;;
  *) echo "unknown arch $arch" >&2; exit 2 ;;
esac
"$objcopy" -O binary "$elf" "$elf.img"
exec "${q[@]}" -machine virt,gic-version=2 -m "${MEM:-1G}" -smp "${CPUS:-4}" \
  -display none -monitor none -nic none -serial stdio -kernel "$elf.img" "$@"
