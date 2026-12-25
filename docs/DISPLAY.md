# Screen, touch, the launcher and apps

## See it

| Where | Command |
|---|---|
| Linux, or WSL with a desktop | `./build.sh && ./run.sh aarch64 gui` |
| Windows, ready-built kernel | install [QEMU for Windows](https://qemu.weilnetz.de/w64/), then run `tools\run-windows.bat` |

Click to touch, drag to draw. Notes are saved in `nebula-disk.img`, created on first run. The Windows script uses `prebuilt/Image-aarch64`, which is
only as new as the last time it was committed.

## Apps

Every app is its own program and process. `init` starts the launcher, which starts an app, waits until it ends and
takes the screen back. HOME ends the app.

| App | Source (`userspace/apps/src/bin/`) | Can reach, besides the screen |
|---|---|---|
| About | `about.rs` | nothing |
| Files | `files.rs` | list and read files |
| Calc | `calc.rs` | nothing |
| Paint | `paint.rs` | nothing |
| Notes | `notes.rs` | one file, `home/note`; up to 1000 characters |

If an app crashes, its memory is freed and the launcher shows a warning. About has a button
that crashes it on purpose so this can be seen.

## Adding an app

1. Write `userspace/apps/src/bin/<name>.rs`: implement `ui::Screen` and take the handles with `libos::grants`.
2. Add `<name>` to `build.sh`, `kernel/build.rs` and the `programs!` list in `kernel/src/main.rs`.
3. Add it to `APPS` in `userspace/launcher/src/main.rs` with the permissions it needs.
4. Add a test to `tools/ui-test.py`.

Apps are built into the kernel image. Installing one without rebuilding is not possible yet.

## Parts

| Part | Where |
|---|---|
| virtio queue, GPU and tablet drivers | `kernel/src/drivers/virtio.rs`, `display.rs` |
| System calls `SCREEN`, `BLIT`, `TOUCH` | `kernel/src/syscall/` |
| Drawing and font, touch events, keyboard, calculator | `kernel/src/gfx.rs`, `touch.rs`; `userspace/libos/src/edit.rs`, `calc.rs` |
| App toolkit (bars, buttons, launching) | `userspace/libos/src/ui.rs` |
| Launcher | `userspace/launcher/src/main.rs` |
| Automated screen test | `tools/ui-test.py aarch64 --shots screenshots` |

## Permissions

Drawing and reading touches need a display handle. The kernel gives it, with the filesystem,
to `init`, which passes both to the launcher, which passes each app only what the table above lists. A program draws into
its own memory and asks the kernel to copy a rectangle to the screen; it never gets the real
framebuffer.

## Limits

- QEMU's virtio devices only. A phone's screen and touch panel need their own drivers.
- **A frozen app cannot be closed.** HOME is handled by the app itself and there is no way
  to stop another process yet. This is next.
- One app at a time: no background apps and no app switcher.
- A Paint drawing is gone when you leave the app. A note is saved when you press HOME, so
  it is lost if the machine is switched off while Notes is open.
- Both drivers are polled, and copying a full frame holds the kernel lock.
- The keyboard types capitals only, with no cursor movement or scrolling.
