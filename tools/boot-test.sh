#!/usr/bin/env bash
# End-to-end bootloader tests in QEMU. Usage: tools/boot-test.sh aarch64|armv7
set -uo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
arch="${1:?usage: tools/boot-test.sh aarch64|armv7}"
case "$arch" in
  aarch64) q=(qemu-system-aarch64 -cpu cortex-a53); kernel=dist/aarch64/Image; loader=dist/aarch64/Boot
           loop='\x00\x00\x00\x14' ;;   # b .
  armv7)   q=(qemu-system-arm -cpu cortex-a7); kernel=dist/armv7/zImage; loader=dist/armv7/Boot
           loop='\xfe\xff\xff\xea' ;;   # b .
  *) echo "unknown arch $arch" >&2; exit 2 ;;
esac
work="$(mktemp -d)"
disk="$work/boot.img"
failed=0

# Run until QEMU powers off or, for a kernel that never will, until `until` is printed.
# Limits are generous because shared CI machines are slow.
run_qemu() { # until, qemu drive arguments...
  local until="$1" pid i; shift
  : > "$work/log"
  timeout 180 "${q[@]}" -machine virt,gic-version=2 -m 1G -smp 4 -display none -monitor none \
    -nic none -serial "file:$work/log" -kernel "$loader" -append selftest \
    -global virtio-mmio.force-legacy=false "$@" >/dev/null 2>&1 &
  pid=$!
  for ((i = 0; i < 1800; i++)); do
    kill -0 "$pid" 2>/dev/null || break
    if [[ -n "$until" ]] && grep -aq -- "$until" "$work/log"; then kill "$pid" 2>/dev/null; break; fi
    sleep 0.1
  done
  wait "$pid" 2>/dev/null
}
boot() { # [until]
  run_qemu "${1:-}" -drive "file=$disk,format=raw,if=none,id=b0" -device virtio-blk-device,drive=b0
}
expect() { # description pattern
  if grep -aq -- "$2" "$work/log"; then echo "PASS $1"; else
    echo "FAIL $1"; failed=1; sed 's/^/    | /' "$work/log" | tail -12; fi
}
status() { python3 tools/mkboot.py status "$disk" > "$work/log"; }
damage() { # slot: flip a byte in the middle of its image
  python3 - "$disk" "$1" <<'PY'
import sys
with open(sys.argv[1], "r+b") as f:
    f.seek((2048 + int(sys.argv[2]) * 16384 + 4) * 512 + 7)
    b = f.read(1)
    f.seek(-1, 1)
    f.write(bytes([b[0] ^ 1]))
PY
}

python3 tools/mkboot.py create "$disk" --arch "$arch" "$kernel"
boot
expect "loader starts slot A" "boot: slot A, .* sha256 ok"
expect "kernel passes its self-test when started by the loader" "SELFTEST: PASS"
expect "kernel marks the slot good" "slot A marked good"
status; expect "success is recorded on disk" "slot A: priority=1 tries=0 successful=1"

# An update whose kernel hangs: three attempts, then back to A.
printf "$loop" > "$work/hang.bin"
python3 tools/mkboot.py update "$disk" --arch "$arch" "$work/hang.bin" >/dev/null
for n in 1 2 3; do
  boot "boot: slot B, .* ok"
  expect "hanging update, attempt $n uses slot B" "boot: slot B"
done
boot
expect "after three failures the loader returns to slot A" "boot: slot A"
expect "and the system works" "SELFTEST: PASS"

# A good update, then damage it.
python3 tools/mkboot.py update "$disk" --arch "$arch" "$kernel" >/dev/null
boot
expect "good update boots from slot B" "boot: slot B"
expect "and is marked good" "slot B marked good"
damage 1
boot
expect "damaged image is detected" "slot B is damaged"
expect "loader falls back to slot A" "boot: slot A"
damage 0
boot
expect "with both damaged nothing is started" "no bootable slot"

# A second, unrelated disk must not hide the boot disk, whichever is probed first.
disk="$work/boot2.img"
python3 tools/mkboot.py create "$disk" --arch "$arch" "$kernel"
truncate -s 16M "$work/data.img"
for order in first second; do
  drives=(-drive "file=$disk,format=raw,if=none,id=b0" -device virtio-blk-device,drive=b0)
  data=(-drive "file=$work/data.img,format=raw,if=none,id=d0" -device virtio-blk-device,drive=d0)
  if [[ $order == first ]]; then all=("${drives[@]}" "${data[@]}"); else all=("${data[@]}" "${drives[@]}"); fi
  run_qemu "" "${all[@]}"
  expect "boot disk found beside a data disk (boot disk $order)" "boot: slot A"
  expect "kernel passes with both disks (boot disk $order)" "SELFTEST: PASS"
done

# A loader built with a key starts only what that key signed.
python3 tools/mkboot.py keygen "$work/key.pem"
python3 tools/mkboot.py keygen "$work/other.pem"
NEBULA_BOOT_PUBKEY="$(python3 tools/mkboot.py pubkey "$work/key.pem")" bash build.sh "$arch" >/dev/null 2>&1 \
  || { echo "FAIL building the loader with a key"; exit 1; }
# Whatever happens next, leave an ordinary build behind.
trap 'bash build.sh "$arch" >/dev/null 2>&1' EXIT
disk="$work/signed.img"
python3 tools/mkboot.py create "$disk" --arch "$arch" --key "$work/key.pem" "$kernel"
boot
expect "a signed image boots" "boot: slot A, .* signature ok"
expect "and passes its self-test" "SELFTEST: PASS"
expect "and is marked good" "slot A marked good"
python3 tools/mkboot.py update "$disk" --arch "$arch" --key "$work/other.pem" "$kernel" >/dev/null
boot
expect "an image signed with another key is refused" "slot B is not signed with our key"
expect "and the previous one is used" "boot: slot A, .* signature ok"
python3 tools/mkboot.py update "$disk" --arch "$arch" "$kernel" >/dev/null
boot
expect "an unsigned image is refused" "slot B is not signed with our key"
expect "and the previous one is used again" "boot: slot A, .* signature ok"

[[ $failed == 0 ]] && echo "boot tests ($arch): all passed" || echo "boot tests ($arch): FAILED"
exit "$failed"
