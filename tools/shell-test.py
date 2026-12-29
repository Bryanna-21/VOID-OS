#!/usr/bin/env python3
"""Drive init and the recovery shell over the serial console in QEMU.

Usage: tools/shell-test.py aarch64|armv7     (run ./build.sh first)
"""
import argparse
import os
import socket
import subprocess
import sys
import tempfile
import time

PATIENCE = 90  # seconds; shared CI machines are slow


class Failure(Exception):
    pass


class Console:
    def __init__(self, arch, work, extra=()):
        qemu, cpu, kernel = {
            "aarch64": ("qemu-system-aarch64", "cortex-a53", "dist/aarch64/Image"),
            "armv7": ("qemu-system-arm", "cortex-a7", "dist/armv7/zImage"),
        }[arch]
        path = os.path.join(work, "serial.sock")
        if os.path.exists(path):
            os.remove(path)
        # QEMU waits for the connection, so no output is lost.
        self.process = subprocess.Popen(
            [qemu, "-machine", "virt,gic-version=2", "-cpu", cpu, "-m", "1G", "-smp", "4",
             "-display", "none", "-monitor", "none", "-nic", "none", "-kernel", kernel,
             "-global", "virtio-mmio.force-legacy=false",
             "-serial", f"unix:{path},server=on,wait=on", *extra],
            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        deadline = time.monotonic() + PATIENCE
        while True:
            self.sock = socket.socket(socket.AF_UNIX)
            try:
                self.sock.connect(path)
                break
            except OSError:
                self.sock.close()
                if time.monotonic() > deadline or self.process.poll() is not None:
                    raise Failure("QEMU did not start")
                time.sleep(0.1)
        self.sock.settimeout(0.2)
        self.log = ""
        self.seen = 0  # output before this has been matched

    def expect(self, text):
        """Wait until `text` appears after the last match; return what came before it."""
        deadline = time.monotonic() + PATIENCE
        while True:
            at = self.log.find(text, self.seen)
            if at >= 0:
                before = self.log[self.seen:at]
                self.seen = at + len(text)
                return before
            if time.monotonic() > deadline:
                raise Failure(f"never printed: {text!r}")
            try:
                data = self.sock.recv(4096)
            except socket.timeout:
                continue
            if not data:
                raise Failure(f"QEMU stopped before printing: {text!r}")
            self.log += data.decode("utf-8", "replace").replace("\r", "")

    def type(self, text):
        # A byte at a time: the serial port holds only 16.
        for b in text.encode():
            self.sock.send(bytes([b]))
            time.sleep(0.01)

    def close(self):
        self.process.kill()
        self.process.wait()


def check(name, ok, output=""):
    if not ok:
        raise Failure(f"{name}: got {output!r}")
    print("PASS", name, flush=True)


def shell(c):
    c.expect("shell: recovery shell ready")
    c.expect("> ")
    check("init starts the recovery shell", True)

    def run(line, *wanted):
        c.type(line + "\r")
        c.expect("\n")
        out = ""
        for w in wanted:
            out += c.expect(w) + w
        out += c.expect("> ")
        return out

    check("help lists the commands", True, run("help", "write NAME TEXT"))
    run("ls", "sys/init", "sys/shell", "sys/launcher")
    check("ls shows the system programs", True)
    run("write home/hello  nebula says hi")
    out = run("cat home/hello", "nebula says hi")
    check("write and cat round-trip a file", "nebula says hi" in out, out)
    run("rm home/hello")
    run("cat home/hello", "not found")
    check("rm removes the file", True)
    run("write sys/shell broken", "system files are protected")
    check("system files cannot be overwritten", True)
    run("write home/a alpha")
    run("cp home/a home/b")
    run("mv home/b home/c")
    run("cat home/c", "alpha")
    run("cat home/b", "not found")
    check("cp copies and mv renames", True)
    run("cp home/a home/c", "home/c: ")
    run("mv home/a home/c", "home/a: ")
    run("cat home/a", "alpha")
    check("neither replaces a file that exists", True)
    run("mv sys/shell home/s", "system files are protected")
    run("cp home/a sys/x", "system files are protected")
    run("mkdir home/dir", "home/dir: ")
    run("rm home/a")
    run("rm home/c")
    check("the system stays protected", True)
    run("catx\x08 nothing", "not found")
    check("backspace edits the line", True)
    run("frobnicate", "unknown command")
    run("cat", "which file?")
    check("mistakes are reported", True)
    run("info", "cpu(s), 1024 MiB RAM")
    run("mem", "KiB free of 1024 MiB")
    run("uptime", "up 00:")
    check("info, mem and uptime report", True)
    run("run sys/probe", "sys/probe: ended with 100")
    run("run nothing", "nothing: not found")
    run("run sys/shell", "shell: no filesystem", "sys/shell: ended with 2")
    check("run starts programs without permissions", True)
    run("test", "selftest: 49 passed, 0 failed", "sys/selftest: ended with 0")
    check("the user-space self-test passes from the shell", True)
    bad = [w for w in ("PANIC", "FATAL", "[FAIL]") if w in c.log]
    check("no panics or failures", not bad, str(bad))


def main():
    p = argparse.ArgumentParser()
    p.add_argument("arch", choices=["aarch64", "armv7"])
    a = p.parse_args()
    os.chdir(os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
    with tempfile.TemporaryDirectory() as work:
        c = None
        try:
            c = Console(a.arch, work)
            shell(c)
            c.close()
            # A screen too small for the launcher: it keeps stopping, and the shell stays.
            c = Console(a.arch, work, [
                "-device", "virtio-gpu-device,xres=300,yres=400",
                "-device", "virtio-tablet-device"])
            c.expect("init: giving up on launcher")
            restarts = c.log.count("init: launcher stopped with 1, starting it again")
            check("init restarts a failing launcher five times, then gives up",
                  restarts == 5, c.log[-600:])
            c.type("uptime\r")
            c.expect("up 00:")
            check("the recovery shell still works without the launcher", True)
        except Failure as e:
            print("FAIL", e)
            print((c.log if c else "")[-3000:])
            sys.exit(1)
        finally:
            if c:
                c.close()
    print(f"shell tests ({a.arch}): all passed")


if __name__ == "__main__":
    main()
