@echo off
rem Nebula OS in a window on Windows, using the ready-built kernel. Click to touch.
rem Needs QEMU for Windows (https://qemu.weilnetz.de/w64/).
setlocal
set "QEMU=%ProgramFiles%\qemu\qemu-system-aarch64.exe"
set "IMG=%ProgramFiles%\qemu\qemu-img.exe"
if not exist "%QEMU%" set "QEMU=qemu-system-aarch64.exe"
if not exist "%IMG%" set "IMG=qemu-img.exe"
rem Notes are kept on this disk. Delete the file to start again.
set "DISK=%~dp0..\nebula-disk.img"
if not exist "%DISK%" "%IMG%" create -f raw "%DISK%" 16M
if not exist "%DISK%" goto failed
"%QEMU%" -machine virt,gic-version=2 -cpu cortex-a53 -m 1G -smp 4 -monitor none -nic none -netdev user,id=n0 -device virtio-net-device,netdev=n0 -global virtio-mmio.force-legacy=false -device virtio-gpu-device,xres=480,yres=800 -device virtio-tablet-device -serial stdio -drive "file=%DISK%,format=raw,if=none,id=d0" -device virtio-blk-device,drive=d0 -kernel "%~dp0..\prebuilt\Image-aarch64"
if errorlevel 1 goto failed
exit /b 0
:failed
pause
exit /b 1
