#!/usr/bin/env bash
# Acceptance matrix in QEMU. Every case must reach SELFTEST: PASS with no [FAIL] line.
set -uo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")"
REPEAT="${REPEAT:-3}"
pass=0; fail=0
one() { # arch cpu mem smp machine-extra
  local q img log
  if [[ $1 == aarch64 ]]; then q=qemu-system-aarch64; img=dist/aarch64/Image; else q=qemu-system-arm; img=dist/armv7/zImage; fi
  log="$(mktemp)"
  local gic=",gic-version=2"; [[ $5 == *gic-version* ]] && gic=""
  timeout 90 "$q" -machine "virt$gic$5" -cpu "$2" -m "$3" -smp "$4" -display none \
    -monitor none -nic none -serial "file:$log" -append selftest -kernel "$img" >/dev/null 2>&1
  local rc=$?
  local summary; summary="$(grep -a -- '-- done' "$log" | tr -d '\r')"
  if [[ $rc == 0 ]] && grep -aq "SELFTEST: PASS" "$log" && ! grep -aqE "\[FAIL\]|FATAL|PANIC" "$log"; then
    pass=$((pass+1)); printf 'PASS %-8s %-11s mem=%-5s smp=%s %-22s %s\n' "$1" "$2" "$3" "$4" "${5:-}" "$summary"
  else
    fail=$((fail+1)); printf 'FAIL %-8s %-11s mem=%-5s smp=%s %s rc=%s\n' "$1" "$2" "$3" "$4" "${5:-}" "$rc"; grep -aE "FAIL|FATAL|PANIC|ESR|DFSR|ELR|PC=" "$log"; tail -8 "$log"
  fi
  rm -f "$log"
}
for r in $(seq "$REPEAT"); do
  echo "== round $r"
  for cpu in cortex-a53 cortex-a57 cortex-a72; do one aarch64 $cpu 1G 4 ""; done
  one aarch64 cortex-a53 1G 1 ""
  one aarch64 cortex-a53 1G 2 ""
  one aarch64 cortex-a53 1536M 8 ""
  one aarch64 cortex-a53 4G 8 ""
  one aarch64 cortex-a53 6G 4 ""
  one aarch64 cortex-a53 1G 4 ",gic-version=3"
  one aarch64 cortex-a53 1G 4 ",virtualization=on"
  one aarch64 cortex-a53 1G 4 ",virtualization=on,gic-version=3"
  for cpu in cortex-a7 cortex-a15; do one armv7 $cpu 1G 4 ""; done
  one armv7 cortex-a7 1G 1 ""
  one armv7 cortex-a7 1G 2 ""
  one armv7 cortex-a7 2G 8 ""
  one armv7 cortex-a15 1G 4 ",virtualization=on"
done
echo "matrix: $pass passed, $fail failed"
[[ $fail == 0 ]]
