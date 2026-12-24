@echo off
rem Nebula OS in a window on Windows, using the ready-built kernel. Click to touch.
rem Needs QEMU for Windows (https://qemu.weilnetz.de/w64/).
setlocal
set "QEMU=%ProgramFiles%\qemu\qemu-system-aarch64.exe"
if not exist "%QEMU%" set "QEMU=qemu-system-aarch64.exe"
"%QEMU%" -machine virt,gic-version=2 -cpu cortex-a53 -m 1G -smp 4 -monitor none -nic none -global virtio-mmio.force-legacy=false -device virtio-gpu-device,xres=480,yres=800 -device virtio-tablet-device -serial stdio -kernel "%~dp0..\prebuilt\Image-aarch64"
if errorlevel 1 pause
