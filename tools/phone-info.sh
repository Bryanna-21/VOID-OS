#!/usr/bin/env bash
# Read (never change) what is needed to port VOID OS to an Android phone, over USB.
# On the phone: Settings > About phone > tap "Build number" seven times, then turn on
# Developer options > USB debugging. Needs adb (Android platform-tools) on the computer.
# No serial number, IMEI or anything of yours is read.
set -euo pipefail
command -v adb >/dev/null || { echo "adb is not installed (Android platform-tools)" >&2; exit 1; }
adb get-state >/dev/null 2>&1 || { echo "no phone found: plug it in and accept the prompt on it" >&2; exit 1; }
for p in ro.product.manufacturer ro.product.model ro.product.device ro.soc.manufacturer \
         ro.soc.model ro.board.platform ro.hardware ro.product.cpu.abi \
         ro.build.version.release ro.product.first_api_level ro.boot.slot_suffix \
         ro.boot.flash.locked ro.boot.verifiedbootstate ro.oem_unlock_supported; do
  printf '%s=%s\n' "$p" "$(adb shell getprop "$p" | tr -d '\r')"
done
adb shell cat /proc/meminfo | tr -d '\r' | grep MemTotal
printf 'kernel=%s\n' "$(adb shell uname -r | tr -d '\r')"
adb shell wm size | tr -d '\r'
