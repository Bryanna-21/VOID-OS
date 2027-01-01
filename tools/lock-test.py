#!/usr/bin/env python3
"""The screen lock in QEMU: set, change and remove a PIN, guess wrongly, restart, wait,
damage the record and recover from the console.

Usage: tools/lock-test.py aarch64|armv7 [--shots DIR]     (run ./build.sh first)
"""
import argparse
import importlib.util
import os
import sys
import tempfile
import time

HERE = os.path.dirname(os.path.abspath(__file__))


def load(name):
    spec = importlib.util.spec_from_file_location(name.replace("-", "_"), os.path.join(HERE, name + ".py"))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


ui = load("ui-test")
shell = load("shell-test")
Failure = ui.Failure

# The same geometry as userspace/libos/src/pinpad.rs, the launcher and SETTINGS.
LOCK_BUTTON = (ui.W - 120, ui.TOP + 6, 100, 36)
LOCK_PIN = (ui.W - 180, ui.TOP + 8, 160, 44)
CANCEL = (64, ui.TOP + 130 + 4 * 80 + 8, 352, 48)
GREY = (0x8A, 0x94, 0xAD)


def item(i):
    return (20, ui.TOP + 90 + i * 70, ui.W - 40, 56)


def key(label):
    i = ["1", "2", "3", "4", "5", "6", "7", "8", "9", "DEL", "0", "OK"].index(label)
    return (64 + (i % 3) * 120, ui.TOP + 134 + (i // 3) * 80, 112, 72)


def enter(m, pin):
    for digit in pin:
        m.tap(key(digit))
    m.tap(key("OK"))
    time.sleep(0.5)


def locked(s):
    """The number pad is up and no app icons are."""
    return (not ui.home_shown(s)
            and all(ui.pixel(s, key(k)[0] + 6, key(k)[1] + 6) == (0x22, 0x2C, 0x45) for k in "1590"))


def unlock(t, pin):
    m = t.m
    before = m.serial().count("launcher: unlocked")
    enter(m, pin)
    m.wait_line("launcher: unlocked", before + 1)
    m.until("no home screen", ui.home_shown)


def refused(t, pin, line):
    """Type a PIN that must not open the screen, and wait for the reason."""
    m = t.m
    opened = m.serial().count("launcher: unlocked")
    before = m.serial().count(line)
    enter(m, pin)
    m.wait_line(line, before + 1)
    if m.serial().count("launcher: unlocked") != opened:
        raise Failure(f"{pin} opened the screen")


def lock_page(t):
    m = t.m
    t.open(ui.SETTINGS)
    m.tap(LOCK_PIN)
    time.sleep(0.5)


def lock_now(t):
    m = t.m
    before = m.serial().count("launcher: locked")
    m.tap(LOCK_BUTTON)
    m.wait_line("launcher: locked", before + 1)
    return m.until("no lock screen", locked)


def booted(arch, work, disk, shots, expect_lock=True):
    m = ui.Machine(arch, work, disk)
    t = ui.Suite(m, shots)
    m.wait_line("launcher: ready")
    if expect_lock:
        m.wait_line("launcher: locked")
        m.until("no lock screen", locked)
    else:
        m.until("no home screen", ui.home_shown)
        if "launcher: locked" in m.serial():
            raise Failure("locked with no PIN set")
    return m, t


def set_and_use(arch, work, disk, shots):
    m, t = booted(arch, work, disk, shots, expect_lock=False)
    try:
        lock_page(t)
        t.check("SETTINGS offers a screen lock", m.screen(), "lock-menu.png")
        m.tap(item(0))
        enter(m, "2468")
        enter(m, "2469")
        if "settings: PIN set" in m.serial():
            raise Failure("two different PINs were accepted")
        t.check("two different new PINs are not accepted", m.screen(), "pins-differ.png")
        # Too short: OK does nothing. Then DEL takes back a wrong digit.
        enter(m, "12")
        for digit in ("DEL", "DEL"):
            m.tap(key(digit))
        for digit in "2467":
            m.tap(key(digit))
        m.tap(key("DEL"))
        enter(m, "8")
        enter(m, "2468")
        m.wait_line("settings: PIN set")
        t.check("a PIN is set from SETTINGS", m.screen(), "pin-set.png")
        t.leave(ui.SETTINGS)
        shot = lock_now(t)
        t.check("LOCK locks the screen", shot, "locked.png")
        m.tap(ui.HOME)
        started = m.serial().count("launcher: started ")
        m.tap(ui.icon(ui.FILES))
        time.sleep(1)
        if m.serial().count("launcher: started ") != started or not locked(m.screen()):
            raise Failure("something opened from the lock screen")
        t.check("nothing opens from the lock screen")
        refused(t, "1111", "lock: wrong PIN, 1 in a row")
        t.check("a wrong PIN is refused", m.screen(), "wrong-pin.png")
        unlock(t, "2468")
        t.check("the right PIN unlocks", m.screen(), "home-lock.png")
        t.healthy()
    finally:
        m.close()


def guessing(arch, work, disk, shots):
    m, t = booted(arch, work, disk, shots)
    try:
        t.check("a restart locks the screen")
        for i in range(1, 6):
            refused(t, "0000", f"lock: wrong PIN, {i} in a row")
        refused(t, "2468", "launcher: too soon to try a PIN")
        t.check("after five wrong PINs even the right one must wait", m.screen(), "wait.png")
    finally:
        m.close()
    m, t = booted(arch, work, disk, shots)
    try:
        refused(t, "2468", "launcher: too soon to try a PIN")
        t.check("restarting does not skip the wait")
        time.sleep(31)
        unlock(t, "2468")
        t.check("the right PIN works once the wait is over")
        t.healthy()
    finally:
        m.close()


def idle_change_remove(arch, work, disk, shots):
    m, t = booted(arch, work, disk, shots)
    try:
        unlock(t, "2468")
        start = time.monotonic()
        before = m.serial().count("launcher: locked")
        m.wait_line("launcher: locked", before + 1)
        # The guest's clock and this one need not agree exactly.
        if time.monotonic() - start < 45:
            raise Failure("locked too soon")
        m.until("no lock screen", locked)
        t.check("an untouched home screen locks itself after a minute")
        unlock(t, "2468")

        lock_page(t)
        m.tap(item(0))  # CHANGE PIN
        wrong = m.serial().count("lock: wrong PIN")
        enter(m, "9999")
        m.wait_line("lock: wrong PIN", wrong + 1)
        enter(m, "2468")
        enter(m, "135790")
        enter(m, "135790")
        m.wait_line("settings: PIN set", 1)
        t.check("changing the PIN needs the present one")
        t.leave(ui.SETTINGS)
        lock_now(t)
        refused(t, "2468", "lock: wrong PIN, 1 in a row")
        unlock(t, "135790")
        t.check("only the new PIN unlocks")

        lock_page(t)
        m.tap(item(1))  # REMOVE PIN
        m.tap(CANCEL)
        time.sleep(0.5)
        if "settings: PIN removed" in m.serial():
            raise Failure("CANCEL removed the PIN")
        m.tap(item(1))
        enter(m, "135790")
        m.wait_line("settings: PIN removed")
        t.leave(ui.SETTINGS)
        before = m.serial().count("launcher: locked")
        m.tap(LOCK_BUTTON)
        time.sleep(1)
        if m.serial().count("launcher: locked") != before:
            raise Failure("locked after the PIN was removed")
        t.check("removing the PIN takes the lock away", m.screen(), "removed.png")
        t.healthy()
    finally:
        m.close()
    m, t = booted(arch, work, disk, shots, expect_lock=False)
    try:
        t.check("and it stays away after a restart")
        lock_page(t)
        m.tap(item(0))
        enter(m, "4321")
        enter(m, "4321")
        m.wait_line("settings: PIN set")
        t.leave(ui.SETTINGS)
    finally:
        m.close()


def console(arch, disk):
    return shell.Console(arch, os.path.dirname(disk), [
        "-device", "virtio-gpu-device,xres=480,yres=800", "-device", "virtio-tablet-device",
        "-drive", f"file={disk},format=raw,if=none,id=d0", "-device", "virtio-blk-device,drive=d0"])


def run(c, line, wanted):
    c.type(line + "\r")
    c.expect("\n")
    out = c.expect("> ")
    shell.check(f"console: {line}: {wanted}", wanted in out, out)


def from_the_console(arch, disk):
    c = console(arch, disk)
    try:
        c.expect("launcher: locked")
        c.type("\r")
        c.expect("> ")
        # The record cannot be read, replaced, removed or copied by any program.
        run(c, "cat sys/lock", "permission denied")
        run(c, "cp sys/lock home/stolen", "permission denied")
        run(c, "cat home/stolen", "not found")
        run(c, "write sys/lock x", "system files are protected")
        run(c, "rm sys/lock", "system files are protected")
        run(c, "mv sys/lock home/stolen", "system files are protected")
        run(c, "cat sys//lock", "not found")
        run(c, "pin", "a PIN is set")
        c.type("pin reset\r")
        c.expect("the PIN was removed")
        c.expect("launcher: unlocked")
        shell.check("the console can remove a forgotten PIN, and the screen opens", True)
    finally:
        c.close()


def damaged(arch, work, disk, shots):
    m, t = booted(arch, work, disk, shots, expect_lock=False)
    try:
        lock_page(t)
        m.tap(item(0))
        enter(m, "4321")
        enter(m, "4321")
        m.wait_line("settings: PIN set")
        t.leave(ui.SETTINGS)
    finally:
        m.close()
    with open(disk, "rb") as f:
        image = f.read()
    if b"PIN1" not in image:
        raise Failure("the record is not where expected on the disk")
    with open(disk, "wb") as f:
        f.write(image.replace(b"PIN1", b"XXXX"))
    m, t = booted(arch, work, disk, shots)
    try:
        enter(m, "4321")
        time.sleep(1)
        if "launcher: unlocked" in m.serial() or not locked(m.screen()):
            raise Failure("a damaged record opened the screen")
        t.check("a damaged record keeps the screen locked", m.screen(), "damaged.png")
    finally:
        m.close()
    c = console(arch, disk)
    try:
        c.expect("launcher: locked")
        c.type("pin reset\r")
        c.expect("launcher: unlocked")
        shell.check("and the console recovers it", True)
    finally:
        c.close()


def main():
    p = argparse.ArgumentParser()
    p.add_argument("arch", choices=["aarch64", "armv7"])
    p.add_argument("--shots", help="directory for PNG screenshots")
    a = p.parse_args()
    if a.shots:
        a.shots = os.path.abspath(a.shots)
        os.makedirs(a.shots, exist_ok=True)
    os.chdir(os.path.join(HERE, ".."))
    with tempfile.TemporaryDirectory() as work:
        disk = os.path.join(work, "lock.img")
        with open(disk, "wb") as f:
            f.truncate(16 << 20)
        try:
            set_and_use(a.arch, work, disk, a.shots)
            guessing(a.arch, work, disk, a.shots)
            idle_change_remove(a.arch, work, disk, a.shots)
            from_the_console(a.arch, disk)
            damaged(a.arch, work, disk, a.shots)
        except (Failure, shell.Failure) as e:
            print("FAIL", e)
            log = os.path.join(work, "serial.log")
            if os.path.exists(log):
                with open(log, "rb") as f:
                    print(f.read().decode("utf-8", "replace")[-3000:])
            sys.exit(1)
    print(f"lock tests ({a.arch}): all passed")


if __name__ == "__main__":
    main()
