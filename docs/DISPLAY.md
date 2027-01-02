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

| HOME | What happens |
|---|---|
| Tap | The app saves and ends |
| Hold 1 second | The same, without waiting for the finger to lift |
| Hold 2 seconds | If the app has not left by itself, the launcher stops it and says it was closed |

A frozen app that is closed this way saves nothing.

| App | Source (`userspace/apps/src/bin/`) | Can reach, besides the screen |
|---|---|---|
| About | `about.rs` | nothing |
| Files | `files.rs` | all files: list, rename or move, copy, delete |
| Calc | `calc.rs` | nothing |
| Paint | `paint.rs` | nothing |
| Notes | `notes.rs` | three files, `home/note`, `home/note2`, `home/note3`; up to 2000 characters each |
| Clock | `clock.rs` | nothing |
| Settings | `settings.rs` | the settings file, and setting the screen lock's PIN |
| System | `system.rs` | running programs, the system log (read only), installing and removing apps, reading all files to find packages, restart and power off |
| BridgeLine | `bridgeline.rs` | the network, reading files, its bookmarks |
| EXILE Store | `store.rs` | the network, the files, installing apps |
| Guardian | `guardian.rs` | keeping apps off the network and verifying them, reading files |

The home screen is EXILE Launcher. Its search bar finds apps by name, names files and works
out sums. See `NETWORK.md` for the three apps that use the network or manage it.

The keyboard starts in small letters. SHIFT once gives one capital or sign, twice locks
(CAPS), and a third tap turns it off. A long note and a long file list scroll when dragged.

If an app crashes, its memory is freed and the launcher shows a warning. About has a button
that crashes it and one that freezes it, so both can be seen.

## Files and Notes

In Files, tap a file to rename or move it, copy it, or delete it. Renaming takes a whole
path, so typing another folder or volume moves the file. A copy or rename never replaces
an existing file. DELETE needs a second tap. Files under `sys/` can be seen but not changed.
Files does not show file contents, and it cannot make folders; the shell's `mkdir` can.

Files can read and write every other file, but cannot pass that access to another program.

Notes has three notes, chosen with the tabs at the top. Changing tabs saves first. There are
three because a program receives at most four handles when it starts.

## Screen lock

SETTINGS, then LOCK PIN, sets a PIN of 4 to 8 digits, changes it or removes it. Changing or
removing needs the present PIN. With a PIN set the screen locks:

- when the system starts,
- when LOCK is tapped beside the search bar,
- after a minute without a touch on the home screen.

An app that is open is not locked over: the minute counts only on the home screen.

After five wrong PINs in a row there is a wait of 30 seconds before the next try, doubling
up to 15 minutes. Restarting does not skip it.

The kernel keeps a salted hash in `sys/lock`. No program can read, change or copy that
file. A damaged record keeps the screen locked.

**Forgotten PIN:** type `pin reset` in the recovery shell on the serial console. Anyone who
can use that console can do the same, and can read the files, so the lock protects the
screen only.

## System and Settings

SYSTEM shows each program's memory and processor time, and the newest lines of
`home/system.log`. Its APPS page installs and removes packages (see `PACKAGES.md`). RESTART and POWER OFF need a second tap. The shell has `ps`, `reboot`
and `poweroff`.

SET DATE AND TIME, in Settings, moves the clock by days, hours and minutes. The machine's
own clock is not changed; the difference is saved and applied at each start.
USE DEVICE CLOCK removes it. A machine with no clock cannot have its time set.

## Phone, Messages and Contacts

CONTACTS keeps `home/contacts`. PHONE and MESSAGES may read it, and are given the screen with
the right to use the modem; no other app has that right. The kernel only carries bytes to and
from the modem (a virtio console in QEMU); the AT commands are in `userspace/libos/src/modem.rs`,
which refuses numbers and message text that could add a command.

Limits: no sound; a call or message arriving while another app is open is not announced;
messages are plain English characters, 160 at most, and one line.

`tools/phone-test.py` plays the modem.

## First start, update and erase

A new or erased phone shows a welcome screen with SET TIME AND PIN and START. SETTINGS,
UPDATE OR ERASE, installs an update (see `BOOTLOADER.md`) or erases everything; erasing asks
for the PIN if one is set. From the console: `update` and `erase everything`.

## Adding an app

1. Write `userspace/apps/src/bin/<name>.rs`: implement `ui::Screen` and take the handles with `libos::grants`.
2. Add `<name>` to `APPS` in `tools/xtask/src/main.rs`, to the list in `kernel/build.rs` and to
   `BUNDLED` in `kernel/src/apps.rs`. It is then built into the kernel as a system `.vpk`.
3. Add it to `APPS` in `userspace/launcher/src/main.rs` with the permissions it needs.
4. Add a test to `tools/ui-test.py`.

These are the built-in apps. To add one without rebuilding the kernel, make it a package
instead: see `PACKAGES.md`.

## Parts

| Part | Where |
|---|---|
| virtio queue, GPU and tablet drivers | `kernel/src/drivers/virtio.rs`, `display.rs` |
| System calls `SCREEN`, `BLIT`, `TOUCH`, `HELD`, `KILL` | `kernel/src/syscall/` |
| Drawing and font, touch events, keyboard, calculator | `kernel/src/gfx.rs`, `touch.rs`; `userspace/libos/src/edit.rs`, `calc.rs` |
| App toolkit (bars, buttons, launching) | `userspace/libos/src/ui.rs` |
| Launcher | `userspace/launcher/src/main.rs` |
| Number pad, PIN rules, PIN record | `userspace/libos/src/pinpad.rs`; `kernel/src/pinlock.rs`, `screenlock.rs` |
| Automated screen tests | `tools/ui-test.py aarch64 --shots screenshots`, `tools/lock-test.py` |

## Permissions

Drawing and reading touches need a display handle. The kernel gives it, with the filesystem,
to `init`, which passes both to the launcher, which passes each app only what the table above lists. A program draws into
its own memory and asks the kernel to copy a rectangle to the screen; it never gets the real
framebuffer.

Only the launcher can ask how long HOME has been held: that needs a further right on the
display handle, which it does not pass to apps. `KILL` works only on a program's own
children, and stops everything they started. The kernel never takes a thread apart from
outside: a stopped program ends as soon as it next enters the kernel, which the timer
forces within one tick.

## Time and settings

The status bar shows local time (East Africa Time until changed). CLOCK adds the date and
a month calendar. SETTINGS changes the time zone, in half hours, and 12 or 24-hour style,
and the date and time, and saves at once; other screens follow when it is left.

## Limits

- QEMU's virtio devices only. A phone's screen and touch panel need their own drivers.
- If the launcher itself freezes, nothing closes it. The serial shell still works.
- One app at a time: no background apps and no app switcher.
- The screen lock does not encrypt anything, and does not lock over an open app.
- A Paint drawing is gone when you leave the app. A note is saved when you press HOME, so
  it is lost if the machine is switched off while Notes is open.
- Both drivers are polled, and copying a full frame holds the kernel lock.
- The keyboard cannot move the cursor; text is changed only at the end.
