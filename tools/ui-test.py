#!/usr/bin/env python3
"""Drive the launcher and apps in QEMU: tap it, then check the pixels and the serial log.

Usage: tools/ui-test.py aarch64|armv7 [--shots DIR]     (run ./build.sh first)
"""
import argparse
import collections
import json
import os
import socket
import struct
import subprocess
import sys
import tempfile
import time
import zlib

W, H = 480, 800
PATIENCE = 90  # seconds; shared CI machines are slow

BACKGROUND = (0x10, 0x16, 0x26)
ACCENT = (0x7C, 0x5C, 0xFF)
ICONS = [(0x2F, 0x80, 0xED), (0x27, 0xAE, 0x60), (0xF2, 0x99, 0x4A), (0xEB, 0x57, 0x57),
         (0x9B, 0x51, 0xE0)]
BANNER = (0x80, 0x20, 0x30)
WHITE = (0xF0, 0xF4, 0xFF)

# The same geometry as the programs in userspace/.
TOP, BOTTOM = 44, 72
BODY = H - TOP - BOTTOM
ABOUT, FILES, CALC, PAINT, NOTES = range(5)
NAMES = ["ABOUT", "FILES", "CALC", "PAINT", "NOTES"]


def icon(i):
    side = min(W * 3 // 10, BODY // 4)
    gap = (W - 2 * side) // 3
    down = min(gap, (BODY - 3 * side) // 4)
    return (gap + (i % 2) * (side + gap), TOP + down + (i // 2) * (side + down), side, side)


def calc_key(label):
    i = "789/456*123-C0=+".index(label)
    gap = 8
    w = (W - 5 * gap) // 4
    h = (BODY - 130 - 5 * gap) // 4
    return (gap + (i % 4) * (w + gap), TOP + 130 + (i // 4) * (h + gap), w, h)


def note_key(label):
    area_h = BODY * 9 // 20
    area_y = TOP + BODY - area_h
    special = {" ": (0, 4, 5), "\n": (5, 4, 3), "\b": (8, 4, 2)}
    if label in special:
        column, row, span = special[label]
    else:
        rows = ["1234567890", "QWERTYUIOP", "ASDFGHJKL-", "ZXCVBNM,.?"]
        row = next(r for r in range(4) if label in rows[r])
        column, span = rows[row].index(label), 1
    w, h = W // 10, area_h // 5
    return (column * w + 2, area_y + row * h + 2, span * w - 4, h - 4)


HOME = (W // 4, H - BOTTOM + 12, W // 2, BOTTOM - 24)
CRASH = (20, TOP + BODY - 70, W - 40, 52)
CLEAR = (W - 110, TOP + 10, 100, 44)


def middle(r):
    return r[0] + r[2] // 2, r[1] + r[3] // 2


class Failure(Exception):
    pass


class Machine:
    def __init__(self, arch, work, disk=None, size=(W, H), extra=()):
        self.work = work
        self.size = size
        self.log = os.path.join(work, "serial.log")
        sock = os.path.join(work, "qmp.sock")
        for stale in (self.log, sock):
            if os.path.exists(stale):
                os.remove(stale)
        drive = [] if disk is None else [
            "-drive", f"file={disk},format=raw,if=none,id=d0",
            "-device", "virtio-blk-device,drive=d0"]
        qemu, cpu, kernel = {
            "aarch64": ("qemu-system-aarch64", "cortex-a53", "dist/aarch64/Image"),
            "armv7": ("qemu-system-arm", "cortex-a7", "dist/armv7/zImage"),
        }[arch]
        self.process = subprocess.Popen(
            [qemu, "-machine", "virt,gic-version=2", "-cpu", cpu, "-m", "1G", "-smp", "4",
             "-display", "none", "-monitor", "none", "-nic", "none", "-kernel", kernel,
             "-global", "virtio-mmio.force-legacy=false",
             "-device", f"virtio-gpu-device,xres={size[0]},yres={size[1]}",
             "-device", "virtio-tablet-device",
             "-serial", f"file:{self.log}", "-qmp", f"unix:{sock},server=on,wait=off", *drive, *extra],
            stdout=subprocess.DEVNULL)
        deadline = time.monotonic() + PATIENCE
        while True:
            try:
                self.sock = socket.socket(socket.AF_UNIX)
                self.sock.connect(sock)
                break
            except OSError:
                self.sock.close()
                if time.monotonic() > deadline or self.process.poll() is not None:
                    raise Failure("QEMU did not start")
                time.sleep(0.1)
        self.file = self.sock.makefile("rw")
        self.file.readline()
        self.command("qmp_capabilities")

    def command(self, name, **arguments):
        self.file.write(json.dumps({"execute": name, "arguments": arguments}) + "\n")
        self.file.flush()
        while True:
            reply = json.loads(self.file.readline())
            if "return" in reply:
                return reply["return"]
            if "error" in reply:
                raise Failure(f"{name}: {reply['error']['desc']}")

    def serial(self):
        try:
            with open(self.log, "rb") as f:
                return f.read().decode("utf-8", "replace")
        except FileNotFoundError:
            return ""

    def wait_line(self, text, count=1):
        deadline = time.monotonic() + PATIENCE
        while self.serial().count(text) < count:
            if time.monotonic() > deadline or self.process.poll() is not None:
                raise Failure(f"never printed: {text}")
            time.sleep(0.1)

    def point(self, x, y, down=None):
        events = [
            {"type": "abs", "data": {"axis": axis, "value": -(-v * 32767 // (size - 1))}}
            for axis, v, size in (("x", x, W), ("y", y, H))]
        if down is not None:
            events.append({"type": "btn", "data": {"button": "left", "down": down}})
        self.command("input-send-event", events=events)
        time.sleep(0.15)

    def tap(self, rect):
        x, y = middle(rect)
        self.point(x, y, True)
        self.point(x, y, False)

    def screen(self):
        path = os.path.join(self.work, "screen.ppm")
        self.command("screendump", filename=path)
        with open(path, "rb") as f:
            magic, size, _, pixels = f.read().split(b"\n", 3)
        if magic != b"P6" or size != "{} {}".format(*self.size).encode():
            raise Failure(f"unexpected screen: {magic!r} {size!r}")
        return pixels

    def until(self, what, test):
        """The screen is drawn a moment after the input; poll until `test` holds."""
        deadline = time.monotonic() + PATIENCE
        while True:
            shot = self.screen()
            if test(shot):
                return shot
            if time.monotonic() > deadline:
                raise Failure(what)
            time.sleep(0.2)

    def close(self):
        self.process.kill()
        self.process.wait()


def pixel(shot, x, y):
    at = (y * W + x) * 3
    return tuple(shot[at:at + 3])


def count(shot, rect, colour):
    x, y, w, h = rect
    return sum(pixel(shot, i, j) == colour for j in range(y, y + h) for i in range(x, x + w))


def save_png(path, shot, width=W, height=H):
    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))
    rows = b"".join(b"\0" + shot[y * width * 3:(y + 1) * width * 3] for y in range(height))
    with open(path, "wb") as f:
        f.write(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0))
                + chunk(b"IDAT", zlib.compress(rows, 9)) + chunk(b"IEND", b""))


BODY_RECT = (0, TOP, W, BODY)


def home_shown(s):
    return all(pixel(s, icon(i)[0] + 6, icon(i)[1] + 12) == ICONS[i] for i in range(len(ICONS)))


def body_of(s):
    return s[W * TOP * 3:W * (H - BOTTOM) * 3]


class Suite:
    def __init__(self, m, shots):
        self.m = m
        self.shots = shots

    def check(self, name, shot=None, file=None):
        print("PASS", name, flush=True)
        if self.shots and shot is not None and file:
            save_png(os.path.join(self.shots, file), shot)

    def open(self, app):
        """Tap an icon and wait until the app has drawn its own screen."""
        m, name = self.m, NAMES[app]
        before = m.serial().count(f"launcher: started {name} ")
        m.tap(icon(app))
        m.wait_line(f"launcher: started {name} ", before + 1)
        return m.until(f"{name} not drawn",
                       lambda s: not home_shown(s) and pixel(s, *middle(HOME)) != BACKGROUND
                       and count(s, (0, 0, 200, TOP), WHITE) > 20
                       and count(s, BODY_RECT, WHITE) > 100)

    def leave(self, app):
        m, name = self.m, NAMES[app]
        before = m.serial().count(f"launcher: {name} ended with 0")
        m.tap(HOME)
        m.wait_line(f"launcher: {name} ended with 0", before + 1)
        m.until("no home screen", home_shown)

    def healthy(self):
        log = self.m.serial()
        for bad in ("PANIC", "FATAL", "launcher: FAIL", "init: giving up", "files: FAIL", "about: FAIL"):
            if bad in log:
                raise Failure(f"the log contains {bad}")


def apps(t):
    m = t.m
    m.wait_line("launcher: ready")
    t.check("the kernel found the screen and touch input"
            if f"display: {W}x{H}, touch" in m.serial() else "home screen started")
    t.check("home screen shows five apps", m.until("no home screen", home_shown), "home.png")

    first_about = t.open(ABOUT)
    t.check("ABOUT runs as its own process", first_about, "about.png")
    t.leave(ABOUT)
    t.check("FILES runs with read access only", t.open(FILES), "files.png")
    t.leave(FILES)

    t.open(CALC)
    for k in "12*34=":
        m.tap(calc_key(k))
    m.wait_line("calc: 408")
    t.check("the calculator computes 12*34", m.screen(), "calc.png")
    # Down on one key and up on another must press neither.
    before = m.serial().count("calc: ")
    m.point(*middle(calc_key("7")), True)
    m.point(*middle(calc_key("C")), False)
    m.tap(calc_key("+"))
    m.wait_line("calc: ", before + 1)
    if m.serial().count("calc: ") != before + 1:
        raise Failure("sliding off a key pressed something")
    t.check("sliding off a button cancels it")
    t.leave(CALC)

    t.open(PAINT)
    canvas = (0, TOP + 64, W, BODY - 64)
    m.until("paint page not empty", lambda s: count(s, canvas, ACCENT) == 0
            and pixel(s, 4, TOP + 100) == BACKGROUND)
    m.point(100, 300, True)
    for step in range(1, 13):
        m.point(100 + step * 24, 300 + step * 20)
    m.point(388, 540, False)
    shot = m.until("nothing was drawn", lambda s: pixel(s, 244, 420) == ACCENT
                   and pixel(s, 100, 300) == ACCENT
                   # halfway between two reported positions: a line, not dots
                   and pixel(s, 136, 330) == ACCENT)
    t.check("dragging a finger draws", shot, "paint.png")
    seen = m.screen()
    m.until("the clock stopped", lambda s: s[:W * TOP * 3] != seen[:W * TOP * 3])
    t.check("the status bar clock keeps running")
    m.tap(CLEAR)
    m.until("CLEAR did nothing", lambda s: count(s, canvas, ACCENT) == 0)
    t.check("CLEAR empties the page")
    t.leave(PAINT)

    t.open(NOTES)
    m.wait_line("notes: loaded 0 characters")
    for k in "HELLO\nWORLDS\b":
        m.tap(note_key(k))
    typed = m.screen()
    t.leave(NOTES)
    m.wait_line("notes: saved 11 characters")
    t.check("typing on the keyboard, DEL and ENTER work", typed, "notes.png")
    t.open(NOTES)
    m.wait_line("notes: loaded 11 characters")
    time.sleep(0.5)
    again = m.screen()
    # The same text, above the line that says EDITED or SAVED.
    text = (0, TOP, W, 100)
    if count(again, text, WHITE) != count(typed, text, WHITE):
        raise Failure("the reopened note does not show what was typed")
    t.check("the note is still there when the app is opened again")
    t.leave(NOTES)

    t.open(ABOUT)
    m.tap(CRASH)
    m.wait_line("about: reading kernel memory on purpose")
    m.wait_line("launcher: ABOUT ended with ")
    m.wait_line("launcher: ABOUT ended with ", 2)
    ended = m.serial().rsplit("launcher: ABOUT ended with ", 1)[1].split()[0]
    if ended == "0":
        raise Failure("the crash was reported as a normal exit")
    shot = m.until("the launcher did not come back with a warning",
                   lambda s: home_shown(s) and count(s, BODY_RECT, BANNER) > 5000)
    t.check("a crashing app is stopped and the launcher carries on", shot, "crash.png")
    t.open(CALC)
    t.leave(CALC)
    t.check("apps still start after a crash")

    for _ in range(4):
        for app in (CALC, PAINT, NOTES):
            t.open(app)
            t.leave(app)
    last_about = t.open(ABOUT)
    if body_of(last_about) != body_of(first_about):
        if t.shots:
            save_png(os.path.join(t.shots, "about-after.png"), last_about)
        raise Failure("free memory changed after starting and closing apps")
    t.check("twelve more launches leave free memory unchanged")
    t.leave(ABOUT)

    t.healthy()
    t.check("no panics, bad blits refused, permissions enforced")


def persistence(arch, work, shots):
    disk = os.path.join(work, "disk.img")
    with open(disk, "wb") as f:
        f.truncate(16 << 20)
    for turn, expected in enumerate((0, 4)):
        m = Machine(arch, work, disk)
        try:
            t = Suite(m, shots)
            m.wait_line("launcher: ready")
            m.until("no home screen", home_shown)
            t.open(NOTES)
            m.wait_line(f"notes: loaded {expected} characters")
            if turn == 0:
                for k in "VOID":
                    m.tap(note_key(k))
                t.leave(NOTES)
                m.wait_line("notes: saved 4 characters")
            else:
                t.check("the note survives a reboot", m.screen(), "notes-after-reboot.png")
            t.healthy()
        finally:
            m.close()


def colours(shot):
    """How many pixels of each colour, whatever the screen size."""
    return collections.Counter(shot[i:i + 3] for i in range(0, len(shot), 3))


def kernel_screens(arch, work, shots):
    """The kernel's own messages on the screen: the boot log and the fatal error."""
    cases = [
        # Too small for the launcher, so nothing draws over the boot messages.
        ("the boot log is shown on the screen", (300, 400), (), "init: giving up on launcher",
         (0x05, 0x08, 0x10), "boot-log.png"),
        ("a fatal error is shown on the screen", (W, H), ("-append", "overflow"),
         "KERNEL STACK OVERFLOW", (0x50, 0x10, 0x18), "fatal.png"),
    ]
    for name, size, extra, line, background, file in cases:
        m = Machine(arch, work, size=size, extra=extra)
        try:
            m.wait_line(line)

            def shown(s):
                c = colours(s)
                return (c[bytes(background)] > size[0] * size[1] // 2
                        and c[bytes(WHITE)] > 1000)

            shot = m.until(name, shown)
            print("PASS", name, flush=True)
            if shots:
                save_png(os.path.join(shots, file), shot, *size)
        finally:
            m.close()


def main():
    p = argparse.ArgumentParser()
    p.add_argument("arch", choices=["aarch64", "armv7"])
    p.add_argument("--shots", help="directory for PNG screenshots")
    a = p.parse_args()
    os.chdir(os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
    if a.shots:
        os.makedirs(a.shots, exist_ok=True)
    with tempfile.TemporaryDirectory() as work:
        m = None
        try:
            m = Machine(a.arch, work)
            apps(Suite(m, a.shots))
            m.close()
            persistence(a.arch, work, a.shots)
            m = None
            kernel_screens(a.arch, work, a.shots)
        except Failure as e:
            print("FAIL", e)
            print((m.serial() if m else "")[-3000:])
            sys.exit(1)
        finally:
            if m:
                m.close()
    print(f"ui tests ({a.arch}): all passed")


if __name__ == "__main__":
    main()
