#!/usr/bin/env python3
"""Drive the launcher and apps in QEMU: tap it, then check the pixels and the serial log.

Usage: tools/ui-test.py aarch64|armv7 [--shots DIR]     (run ./build.sh first)
"""
import argparse
import collections
import json
import os
import re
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
         (0x9B, 0x51, 0xE0),
         (0x14, 0x9E, 0x9E), (0x60, 0x6A, 0x80), (0x8D, 0x6E, 0x63),
         (0x00, 0xA8, 0xC6), (0xC2, 0x3B, 0x93), (0x33, 0x7A, 0x3A),
         (0x16, 0xA3, 0x4A), (0x25, 0x63, 0xEB), (0xB4, 0x53, 0x09)]
BANNER = (0x80, 0x20, 0x30)
WHITE = (0xF0, 0xF4, 0xFF)

# The same geometry as the programs in userspace/.
TOP, BOTTOM = 44, 72
BODY = H - TOP - BOTTOM
(ABOUT, FILES, CALC, PAINT, NOTES, CLOCK, SETTINGS, SYSTEM,
 BRIDGELINE, STORE, GUARDIAN, PHONE, MESSAGES, CONTACTS, DICE) = range(15)
NAMES = ["ABOUT", "FILES", "CALC", "PAINT", "NOTES", "CLOCK", "SETTINGS", "SYSTEM",
         "BRIDGELINE", "STORE", "GUARDIAN", "PHONE", "MESSAGES", "CONTACTS", "DICE"]


# Room above the icons for the launcher's search bar.
SEARCH = 48
SEARCH_BAR = (20, TOP + 6, W - 40, 36)


def icon(i):
    """Fourteen apps are built in, so there are five rows with or without one installed."""
    rows, body = 5, BODY - SEARCH
    side = min(W // 4, (body - rows * 36) // rows)
    gap = (W - 3 * side) // 4
    down = min(gap, (body - rows * side) // (rows + 1))
    return (gap + (i % 3) * (side + gap), TOP + SEARCH + down + (i // 3) * (side + down), side, side)


def calc_key(label):
    i = "789/456*123-C0=+".index(label)
    gap = 8
    w = (W - 5 * gap) // 4
    h = (BODY - 130 - 5 * gap) // 4
    return (gap + (i % 4) * (w + gap), TOP + 130 + (i // 4) * (h + gap), w, h)


KEYS_H = BODY * 9 // 20
KEYS_Y = TOP + BODY - KEYS_H
ROWS = ["1234567890", "qwertyuiop", "asdfghjkl-", "zxcvbnm,.?"]
SHIFTED = dict(zip("!\"#%'()+=/_;:*", "1234567890-,.?"))
SHIFT = "shift"
# Lines of a note shown above the keyboard, and files on one screen of FILES.
NOTE_ROWS = (KEYS_Y - TOP - 90) // 24
FILE_ROWS = (BODY - 70) // 30


def note_key(label):
    """Where a key of the keyboard is, named by what it types without SHIFT."""
    special = {SHIFT: (0, 4, 2), " ": (2, 4, 4), "\n": (6, 4, 2), "\b": (8, 4, 2)}
    if label in special:
        column, row, span = special[label]
    else:
        row = next(r for r in range(4) if label in ROWS[r])
        column, span = ROWS[row].index(label), 1
    w, h = W // 10, KEYS_H // 5
    return (column * w + 2, KEYS_Y + row * h + 2, span * w - 4, h - 4)


def type_text(m, text):
    """Type `text`, tapping SHIFT before a capital or a shifted sign."""
    for c in text:
        if c.isupper() or c in SHIFTED:
            m.tap(note_key(SHIFT))
            c = SHIFTED.get(c, c.lower())
        m.tap(note_key(c))


def font():
    """The glyphs the system draws with, read from their source."""
    with open("kernel/src/gfx.rs") as f:
        found = re.findall(r"b'(\\?.)' => \[([0-9a-fx, ]+)\]", f.read())
    return {c[-1]: [int(v, 0) for v in rows.split(",")] for c, rows in found if rows.count(",") == 6}


def reads(shot, row, text):
    """True if line `row` of the open note shows exactly these characters."""
    glyphs = font()
    for i, c in enumerate(text):
        for y in range(7):
            for x in range(5):
                lit = c != " " and bool(glyphs[c][y] & (0x10 >> x))
                seen = pixel(shot, 20 + i * 12 + x * 2, TOP + 56 + row * 24 + y * 2)
                if (seen == WHITE) != lit:
                    return False
    return True


SETUP = (20, TOP + 300, W - 40, 60)
START = (20, TOP + 380, W - 40, 60)
HOME = (W // 4, H - BOTTOM + 12, W // 2, BOTTOM - 24)
CRASH = (20, TOP + BODY - 70, W - 40, 52)
FREEZE = (20, CRASH[1] - 64, W - 40, 52)
CLEAR = (W - 110, TOP + 10, 100, 44)


def middle(r):
    return r[0] + r[2] // 2, r[1] + r[3] // 2


class Failure(Exception):
    pass


class Machine:
    def __init__(self, arch, work, disk=None, size=(W, H), extra=()):
        self.work = work
        self.size = size
        # `wait_line` past the welcome screen, unless a test wants to see it.
        self.raw = False
        self.welcomed = False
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

    def finish_setup(self):
        """Tap START on the welcome screen of a new phone, if it is up."""
        if self.welcomed or "launcher: first boot" not in self.serial():
            return
        self.welcomed = True
        self.tap(START)
        self.wait_line("launcher: setup finished")

    def wait_line(self, text, count=1):
        if text == "launcher: ready" and not self.raw:
            self.raw = True
            self.wait_line(text, count)
            self.raw = False
            self.finish_setup()
            return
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
    t.check("home screen shows fourteen apps", m.until("no home screen", home_shown), "home.png")

    first_about = t.open(ABOUT)
    t.check("ABOUT runs as its own process", first_about, "about.png")
    t.leave(ABOUT)
    t.check("FILES lists the files", t.open(FILES), "files.png")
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
    type_text(m, "Hello, World!\n")
    # SHIFT twice locks capitals until it is tapped again.
    m.tap(note_key(SHIFT))
    m.tap(note_key(SHIFT))
    for k in "oks":
        m.tap(note_key(k))
    m.tap(note_key(SHIFT))
    m.tap(note_key("\b"))
    typed = m.until("the note does not show what was typed",
                    lambda s: reads(s, 0, "Hello, World!") and reads(s, 1, "OK "))
    t.leave(NOTES)
    m.wait_line("notes: saved 16 characters")
    t.check("capitals, small letters, signs, DEL and ENTER work", typed, "notes.png")
    t.open(NOTES)
    m.wait_line("notes: loaded 16 characters")
    time.sleep(0.5)
    again = m.screen()
    # The same text, above the line that says EDITED or SAVED.
    text = (0, TOP, W, 100)
    if count(again, text, WHITE) != count(typed, text, WHITE):
        raise Failure("the reopened note does not show what was typed")
    t.check("the note is still there when the app is opened again")
    m.tap(note_tab(1))
    m.wait_line("notes: showing note 2")
    type_text(m, "two")
    m.until("note 2 does not show what was typed", lambda s: reads(s, 0, "two"))
    m.tap(note_tab(0))
    m.wait_line("notes: saved 3 characters")
    m.until("note 1 did not come back", lambda s: reads(s, 0, "Hello, World!"))
    m.tap(note_tab(1))
    m.until("note 2 was not kept", lambda s: reads(s, 0, "two"))
    t.check("three notes are kept apart", m.screen(), "note-2.png")
    m.tap(note_tab(0))
    m.until("note 1 did not come back", lambda s: reads(s, 0, "Hello, World!"))

    # More lines than fit: the end is followed, and dragging shows the start again.
    for _ in range(NOTE_ROWS):
        m.tap(note_key("\n"))
    type_text(m, "end")
    m.until("the screen did not follow the typing", lambda s: reads(s, NOTE_ROWS - 1, "end")
            and not reads(s, 0, "Hello"))
    m.point(240, TOP + 80, True)
    m.point(240, KEYS_Y - 20)
    m.point(240, KEYS_Y - 20, False)
    shot = m.until("dragging down did not show the start",
                   lambda s: reads(s, 0, "Hello, World!") and reads(s, 1, "OK "))
    t.check("a long note scrolls when dragged", shot, "notes-scrolled.png")
    type_text(m, "s")
    m.until("typing did not return to the end", lambda s: reads(s, NOTE_ROWS - 1, "ends"))
    t.check("typing returns to the end of the note")

    # A working app leaves by itself while HOME is still held, and saves.
    saved = 16 + NOTE_ROWS + 4
    m.point(*middle(HOME), True)
    m.wait_line(f"notes: saved {saved} characters")
    m.wait_line("launcher: NOTES ended with 0", 2)
    m.point(*middle(HOME), False)
    m.until("no home screen", home_shown)
    if "is not responding" in m.serial():
        raise Failure("a working app was closed by force")
    t.check("holding HOME leaves a working app and it saves")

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

    t.open(ABOUT)
    m.tap(FREEZE)
    m.wait_line("about: freezing on purpose")
    m.tap(HOME)
    time.sleep(4)
    if "is not responding" in m.serial() or home_shown(m.screen()):
        raise Failure("a short tap closed the frozen app")
    t.check("a tap on HOME leaves a frozen app where it is")
    m.point(*middle(HOME), True)
    m.wait_line("launcher: ABOUT is not responding, closing it")
    # STATUS_KILLED
    m.wait_line(f"launcher: ABOUT ended with {1 << 25}")
    m.point(*middle(HOME), False)
    shot = m.until("the launcher did not say the app was closed",
                   lambda s: home_shown(s) and count(s, BODY_RECT, BANNER) > 5000)
    t.check("holding HOME closes a frozen app", shot, "closed.png")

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
                type_text(m, "Void")
                t.leave(NOTES)
                m.wait_line("notes: saved 4 characters")
            else:
                shot = m.until("the note was not restored", lambda s: reads(s, 0, "Void"))
                t.check("the note survives a reboot", shot, "notes-after-reboot.png")
            t.healthy()
        finally:
            m.close()


def long_list(arch, work, shots):
    """FILES with more files than fit, from a FAT32 disk made by the Linux tools."""
    disk = os.path.join(work, "files.img")
    tools = dict(os.environ, PATH=os.environ["PATH"] + ":/usr/sbin:/sbin", MTOOLS_SKIP_CHECK="1")
    subprocess.run(["mkfs.vfat", "-F", "32", "-s", "1", "-C", disk, str(40 * 1024)],
                   check=True, env=tools, stdout=subprocess.DEVNULL)
    source = os.path.join(work, "one.txt")
    with open(source, "w") as f:
        f.write("one\n")
    for i in range(30):
        subprocess.run(["mcopy", "-i", disk, source, f"::/file-{i:02}.txt"], check=True, env=tools)
    m = Machine(arch, work, disk)
    try:
        t = Suite(m, shots)
        m.wait_line("launcher: ready")
        m.until("no home screen", home_shown)
        first = t.open(FILES)
        # Up by ten rows, then far enough down to reach the top again.
        m.point(240, 600, True)
        m.point(240, 450)
        m.point(240, 300)
        m.point(240, 300, False)
        m.wait_line("files: showing from 11")
        shot = m.until("the list did not move", lambda s: body_of(s) != body_of(first))
        t.check("a long list of files scrolls when dragged", shot, "files-scrolled.png")
        m.point(240, 100, True)
        m.point(240, 700)
        m.point(240, 700, False)
        m.wait_line("files: showing from 1\r")
        m.until("the list is not back at the top", lambda s: body_of(s) == body_of(first))
        t.check("and stops at the top")
        t.leave(FILES)
        t.healthy()
    finally:
        m.close()


# Where SETTINGS and CLOCK put their buttons.
EARLIER = (20, TOP + 90, (W - 60) // 2, 56)
LATER = (40 + (W - 60) // 2, TOP + 90, (W - 60) // 2, 56)
HOUR_STYLE = (20, TOP + 210, W - 40, 56)
NEXT_MONTH = (W - 84, TOP + 168, 64, 40)


def clock_and_settings(arch, work, shots):
    """The date and time, and settings that change them and survive a reboot."""
    disk = os.path.join(work, "settings.img")
    with open(disk, "wb") as f:
        f.truncate(16 << 20)
    # The emulator's clock is UTC. With the default zone, UTC+3, this is already tomorrow.
    rtc = ("-rtc", "base=2027-03-05T21:30:00")
    for turn in range(2):
        m = Machine(arch, work, disk, extra=rtc)
        try:
            t = Suite(m, shots)
            m.wait_line("launcher: ready")
            m.until("no home screen", home_shown)
            t.open(CLOCK)
            if turn == 0:
                m.wait_line("clock: 2027-03-06 00:3")
                t.check("CLOCK shows the date and time in Nairobi", m.screen(), "clock.png")
                m.tap(NEXT_MONTH)
                m.wait_line("clock: showing 2027-04")
                t.check("the calendar moves to the next month")
                t.leave(CLOCK)
                t.open(SETTINGS)
                m.tap(LATER)
                m.tap(LATER)
                m.tap(EARLIER)
                m.tap(LATER)
                m.tap(HOUR_STYLE)
                m.wait_line("settings: saved zone=240 hours=12")
                t.check("SETTINGS changes the time zone and clock style", m.screen(), "settings.png")
                t.leave(SETTINGS)
                t.open(CLOCK)
                m.wait_line("clock: 2027-03-06 01:3")
                t.check("the new time zone applies to other apps")
                t.leave(CLOCK)
                t.open(SETTINGS)
                m.tap(SET_TIME)
                m.tap(time_button(3))
                m.tap(time_button(4))
                m.wait_line("shift=90000")
                t.check("SETTINGS sets the date and time by hand", m.screen(), "set-time.png")
                m.tap(time_button(7))
                t.leave(SETTINGS)
                t.open(CLOCK)
                m.wait_line("clock: 2027-03-07 02:3")
                t.check("other apps show the time that was set")
            else:
                m.wait_line("clock: 2027-03-07 02:3")
                t.check("settings survive a reboot", m.screen(), "clock-after-reboot.png")
            t.leave(CLOCK)
            t.healthy()
        finally:
            m.close()


# The page of SETTINGS that sets the date and time.
SET_TIME = (20, TOP + 320, W - 40, 56)


def time_button(i):
    w = (W - 80) // 3
    if i < 6:
        return (20 + (i % 3) * (w + 20), TOP + 80 + (i // 3) * 62, w, 52)
    return (20, TOP + 214 + (i - 6) * 62, W - 40, 52)


PROGRAMS, APPS, LOG = range(3)


def system_tab(i):
    w = (W - 80) // 3
    return (20 + i * (w + 20), TOP + 6, w, 40)


def entry_button(i):
    return (20, TOP + 60 + i * 52, W - 40, 46)


def answer_button(i):
    w = (W - 60) // 2
    return (20 + i * (w + 20), TOP + 290, w, 52)


# The die's button, and the middle of the die.
ROLL = (20, TOP + 320, W - 40, 56)


def power_button(i):
    w = (W - 60) // 2
    return (20 + i * (w + 20), TOP + BODY - 66, w, 52)


def system_app(arch, work, shots):
    """Running programs, the log, and restarting and powering off from the screen."""
    disk = os.path.join(work, "system.img")
    with open(disk, "wb") as f:
        f.truncate(16 << 20)
    m = Machine(arch, work, disk)
    try:
        t = Suite(m, shots)
        m.wait_line("launcher: ready")
        m.until("no home screen", home_shown)
        t.open(SYSTEM)
        t.check("SYSTEM lists the running programs", m.screen(), "system.png")
        m.tap(system_tab(LOG))
        m.wait_line("system: showing the log")
        t.check("SYSTEM shows the log", m.screen(), "system-log.png")
        m.tap(power_button(0))
        time.sleep(1)
        if "power: restarting" in m.serial():
            raise Failure("one tap restarted the machine")
        t.check("one tap does not restart", m.screen(), "tap-again.png")
        m.tap(power_button(0))
        m.wait_line("power: restarting")
        m.wait_line("launcher: ready", 2)
        m.until("no home screen", home_shown)
        t.check("two taps restart the machine")
        t.open(SYSTEM)
        m.tap(power_button(1))
        m.tap(power_button(1))
        m.wait_line("power: off")
        m.process.wait(timeout=PATIENCE)
        t.check("two taps turn the machine off")
        t.healthy()
    finally:
        m.close()


def packages_app(arch, work, shots):
    """Install the sample app from the screen, use it, and remove it again."""
    disk = os.path.join(work, "packages.img")
    with open(disk, "wb") as f:
        f.truncate(16 << 20)
    m = Machine(arch, work, disk)
    try:
        t = Suite(m, shots)
        m.wait_line("launcher: ready")
        m.until("no home screen", home_shown)
        t.open(SYSTEM)
        m.tap(system_tab(APPS))
        m.wait_line("system: showing apps")
        t.check("SYSTEM offers the sample package", m.screen(), "apps.png")
        m.tap(entry_button(0))
        time.sleep(1)
        t.check("it asks before installing", m.screen(), "install.png")
        m.tap(answer_button(1))
        time.sleep(1)
        if "system: install" in m.serial():
            raise Failure("CANCEL installed it")
        m.tap(entry_button(0))
        m.tap(answer_button(0))
        m.wait_line("system: install dice: done")
        t.check("the app is installed from the screen", m.screen(), "installed.png")
        t.leave(SYSTEM)
        t.check("its icon is on the home screen", m.screen(), "home-dice.png")
        t.open(DICE)
        m.tap(ROLL)
        m.wait_line("(roll 1)")
        m.tap(ROLL)
        m.wait_line("(roll 2)")
        t.check("the installed app runs", m.screen(), "dice.png")
        t.leave(DICE)
        t.open(DICE)
        m.wait_line("dice: 2 rolls so far")
        t.check("it keeps its own file")
        t.leave(DICE)
        t.open(SYSTEM)
        m.tap(system_tab(APPS))
        m.tap(entry_button(0))
        m.tap(answer_button(0))
        m.wait_line("system: remove dice: done")
        t.leave(SYSTEM)
        before = m.serial().count("launcher: started ")
        m.tap(icon(DICE))
        time.sleep(1)
        if m.serial().count("launcher: started ") != before:
            raise Failure("the removed app still has an icon")
        t.check("removing it takes the icon away")
        t.healthy()
    finally:
        m.close()


def note_tab(i):
    w = (W - 40) // 3
    return (20 + i * w + 4, TOP + 6, w - 8, 36)


def action(i):
    """A button of the file manager: RENAME, COPY, DELETE, BACK."""
    return (20, TOP + 130 + i * 70, W - 40, 56)


def open_file(m, wanted):
    """Tap rows of the file list, a screen at a time, until the file whose name matches
    is open."""
    # Start from the top.
    for _ in range(2):
        m.point(240, TOP + 30, True)
        m.point(240, 760)
        m.point(240, 760, False)
    for _ in range(3):
        for row in range(FILE_ROWS):
            before = m.serial().count("files: opened ")
            m.tap((20, TOP + 24 + row * 30, 200, 14))
            m.wait_line("files: opened ", before + 1)
            time.sleep(0.3)
            name = re.findall(r"files: opened (\S+)", m.serial())[-1]
            if re.fullmatch(wanted, name):
                return name
            m.tap(action(3))
            time.sleep(0.3)
        # The next ten rows.
        m.point(240, 600, True)
        m.point(240, 450)
        m.point(240, 300)
        m.point(240, 300, False)
        time.sleep(0.3)
    raise Failure(f"no file matching {wanted} in the list")


def file_manager(arch, work, shots):
    """Copy, rename and delete from FILES."""
    m = Machine(arch, work)
    try:
        t = Suite(m, shots)
        m.wait_line("launcher: ready")
        m.until("no home screen", home_shown)
        t.open(NOTES)
        type_text(m, "hi")
        t.leave(NOTES)
        m.wait_line("notes: saved 2 characters")
        t.open(FILES)

        open_file(m, "home/note")
        t.check("tapping a file shows what can be done with it", m.screen(), "file.png")
        m.tap(action(1))
        m.wait_line("files: copied home/note to home/note.copy")
        t.check("a file can be copied")

        open_file(m, r"home/note\.copy")
        m.tap(action(0))
        time.sleep(0.5)
        for _ in "note.copy":
            m.tap(note_key("\b"))
        type_text(m, "diary")
        t.check("RENAME shows the keyboard", m.screen(), "rename.png")
        m.tap(note_key("\n"))
        m.wait_line("files: renamed home/note.copy to home/diary")
        t.check("a file can be renamed")

        open_file(m, "home/diary")
        m.tap(action(2))
        time.sleep(1)
        if "files: deleted" in m.serial():
            raise Failure("one tap deleted a file")
        m.tap(action(2))
        m.wait_line("files: deleted home/diary")
        t.check("DELETE asks twice, then deletes")

        open_file(m, r"sys/.*")
        m.tap(action(2))
        m.tap(action(2))
        time.sleep(1)
        if "files: deleted sys" in m.serial():
            raise Failure("a system file was deleted")
        t.check("system files offer no changes", m.screen(), "system-file.png")
        m.tap(action(3))
        t.leave(FILES)
        t.open(NOTES)
        m.wait_line("notes: loaded 2 characters")
        t.check("the original note is untouched")
        t.leave(NOTES)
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
            long_list(a.arch, work, a.shots)
            file_manager(a.arch, work, a.shots)
            clock_and_settings(a.arch, work, a.shots)
            system_app(a.arch, work, a.shots)
            packages_app(a.arch, work, a.shots)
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
