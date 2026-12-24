#!/usr/bin/env bash
# Boot in QEMU.
#   ./run.sh aarch64|armv7            run the self-test; non-zero exit unless it passes
#   ./run.sh aarch64|armv7 shell      normal boot with a console (Ctrl-C quits)
#   ./run.sh aarch64|armv7 gui        a window with the home screen; click to touch.
#                                     Notes are kept in nebula-disk.img
# Environment: CPUS=4 MEM=1G DISK=path (persistent disk image, created if missing)
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")"
arch="${1:?usage: ./run.sh aarch64|armv7 [shell] [qemu args]}"; shift
case "$arch" in
  aarch64) q=(qemu-system-aarch64 -machine virt,gic-version=2 -cpu cortex-a53 -kernel dist/aarch64/Image) ;;
  armv7)   q=(qemu-system-arm -machine virt,gic-version=2 -cpu cortex-a7 -kernel dist/armv7/zImage) ;;
  *) echo "unknown arch $arch" >&2; exit 2 ;;
esac
q+=(-m "${MEM:-1G}" -smp "${CPUS:-4}" -monitor none -nic none)
[[ "${1:-}" == gui ]] && DISK="${DISK:-nebula-disk.img}"
if [[ -n "${DISK:-}" ]]; then
  [[ -f "$DISK" ]] || truncate -s 16M "$DISK"
  q+=(-global virtio-mmio.force-legacy=false -drive "file=$DISK,format=raw,if=none,id=d0"
      -device virtio-blk-device,drive=d0)
fi
if [[ "${1:-}" == gui ]]; then
  shift
  exec "${q[@]}" -global virtio-mmio.force-legacy=false \
    -device virtio-gpu-device,xres=480,yres=800 -device virtio-tablet-device -serial stdio "$@"
fi
if [[ "${1:-}" == shell ]]; then
  shift; exec "${q[@]}" -display none -serial stdio "$@"
fi
log="$(mktemp)"; trap 'rm -f "$log"' EXIT
timeout 90 "${q[@]}" -display none -append selftest -serial "file:$log" "$@" || { cat "$log"; echo "QEMU failed or timed out" >&2; exit 1; }
cat "$log"
grep -q "NEBULA-MOBILE SELFTEST: PASS" "$log"
