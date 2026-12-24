#!/usr/bin/env python3
"""Drive the home screen in QEMU: tap it, then check the pixels and the serial log.

Usage: tools/ui-test.py aarch64|armv7 [--shots DIR]     (run ./build.sh first)
"""
import argparse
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
ICONS = [(0x2F, 0x80, 0xED), (0x27, 0xAE, 0x60), (0xF2, 0x99, 0x4A), (0xEB, 0x57, 0x57)]
WHITE = (0xF0, 0xF4, 0xFF)

# The same geometry as user/src/bin/shell.rs.
TOP, BOTTOM = 44, 72


def icon(i):
    side = W * 3 // 10
    gap = (W - 2 * side) // 3
    return (gap + (i % 2) * (side + gap), TOP + gap + (i // 2) * (side + gap), side, side)


def key(label):
    i = "789/456*123-C0=+".index(label)
    gap = 8
    w = (W - 5 * gap) // 4
    h = (H - TOP - BOTTOM - 130 - 5 * gap) // 4
    return (gap + (i % 4) * (w + gap), TOP + 130 + (i // 4) * (h + gap), w, h)


HOME = (W // 4, H - BOTTOM + 12, W // 2, BOTTOM - 24)


def middle(r):
    return r[0] + r[2] // 2, r[1] + r[3] // 2


class Failure(Exception):
    pass


class Machine:
    def __init__(self, arch, work):
        self.work = work
        self.log = os.path.join(work, "serial.log")
        sock = os.path.join(work, "qmp.sock")
        qemu, cpu, kernel = {
            "aarch64": ("qemu-system-aarch64", "cortex-a53", "dist/aarch64/Image"),
            "armv7": ("qemu-system-arm", "cortex-a7", "dist/armv7/zImage"),
        }[arch]
        self.process = subprocess.Popen(
            [qemu, "-machine", "virt,gic-version=2", "-cpu", cpu, "-m", "1G", "-smp", "4",
             "-display", "none", "-monitor", "none", "-nic", "none", "-kernel", kernel,
             "-global", "virtio-mmio.force-legacy=false",
             "-device", f"virtio-gpu-device,xres={W},yres={H}",
             "-device", "virtio-tablet-device",
             "-serial", f"file:{self.log}", "-qmp", f"unix:{sock},server=on,wait=off"],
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
        if magic != b"P6" or size != f"{W} {H}".encode():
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


def save_png(path, shot):
    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))
    rows = b"".join(b"\0" + shot[y * W * 3:(y + 1) * W * 3] for y in range(H))
    with open(path, "wb") as f:
        f.write(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", W, H, 8, 2, 0, 0, 0))
                + chunk(b"IDAT", zlib.compress(rows, 9)) + chunk(b"IEND", b""))


def run(m, shots):
    def check(name, shot=None, file=None):
        print("PASS", name, flush=True)
        if shots and shot is not None and file:
            save_png(os.path.join(shots, file), shot)

    def home_shown(s):
        return all(pixel(s, icon(i)[0] + 6, icon(i)[1] + 12) == ICONS[i] for i in range(4))

    m.wait_line("shell: ready")
    check("the kernel found the screen and touch input"
          if f"display: {W}x{H}, touch" in m.serial() else "home screen started")
    check("home screen shows four apps", m.until("no home screen", home_shown), "home.png")

    body = (0, TOP, W, H - TOP - BOTTOM)
    for i, name in enumerate(["ABOUT", "FILES"]):
        m.tap(icon(i))
        m.wait_line(f"shell: screen {name}")
        shot = m.until(f"{name} not drawn", lambda s: not home_shown(s)
                       and count(s, body, WHITE) > 200)
        check(f"tapping {name} opens it", shot, f"{name.lower()}.png")
        m.tap(HOME)
        m.until("HOME did not return", home_shown)
    check("the HOME button returns")

    m.tap(icon(2))
    m.wait_line("shell: screen CALC")
    for k in "12*34=":
        m.tap(key(k))
    m.wait_line("shell: calc 408")
    check("the calculator computes 12*34", m.screen(), "calc.png")

    # Down on one key and up on another must press neither.
    before = m.serial().count("shell: calc ")
    m.point(*middle(key("7")), True)
    m.point(*middle(key("C")), False)
    m.tap(key("+"))
    m.wait_line("shell: calc ", before + 1)
    if m.serial().count("shell: calc ") != before + 1:
        raise Failure("sliding off a key pressed something")
    check("sliding off a button cancels it")

    m.tap(HOME)
    m.until("no home screen", home_shown)
    m.tap(icon(3))
    m.wait_line("shell: screen PAINT")
    canvas = (0, TOP + 64, W, H - TOP - BOTTOM - 64)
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
    check("dragging a finger draws", shot, "paint.png")

    seen = m.screen()
    m.until("the clock stopped", lambda s: s[:W * TOP * 3] != seen[:W * TOP * 3])
    check("the status bar clock keeps running")

    log = m.serial()
    if "PANIC" in log or "FATAL" in log or "shell: FAIL" in log:
        raise Failure("the log reports a failure")
    check("no panics, and bad blits were refused")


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
            run(m, a.shots)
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
