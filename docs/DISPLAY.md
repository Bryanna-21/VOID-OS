# Screen, touch and the home screen

## See it

| Where | Command |
|---|---|
| Linux, or WSL with a desktop | `./build.sh && ./run.sh aarch64 gui` |
| Windows, ready-built kernel | install [QEMU for Windows](https://qemu.weilnetz.de/w64/), then run `tools\run-windows.bat` |

Click to touch, drag to draw. The Windows script uses `prebuilt/Image-aarch64`, which is
only as new as the last time it was committed.

## Parts

| Part | Where |
|---|---|
| virtio queue, GPU and tablet drivers | `src/virtio.rs`, `src/display.rs` |
| System calls `SCREEN`, `BLIT`, `TOUCH` | `src/abi.rs`, `src/syscall.rs` |
| Drawing and font, touch events, calculator | `src/gfx.rs`, `src/touch.rs`, `src/calc.rs` |
| Home screen program | `user/src/bin/shell.rs` |
| Automated screen test | `tools/ui-test.py aarch64 --shots screenshots` |

## Permissions

Drawing and reading touches need a display handle. The kernel gives one to the home screen
only, along with a read-only filesystem handle. A program draws into its own memory and
asks the kernel to copy a rectangle to the screen; it never gets the real framebuffer.

## Limits

- QEMU's virtio devices only. A phone's screen and touch panel need their own drivers.
- Both drivers are polled: an idle home screen still wakes 50 times a second.
- Copying a full frame holds the kernel lock, so other cores wait meanwhile.
- One program owns the screen: the apps are pages of the home screen, not separate
  processes yet.
- No keyboard, no scrolling, capitals only, and the screen size is fixed at boot.
