#!/usr/bin/env python3
"""Install updates from inside the running system, through the bootloader: a good one, a
damaged one, one for the wrong processor, and factory reset from the console.

Usage: tools/update-test.py aarch64|armv7     (run ./build.sh first; needs mtools, dosfstools)
"""
import argparse
import importlib.util
import os
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))


def load(name):
    spec = importlib.util.spec_from_file_location(name.replace("-", "_"), os.path.join(HERE, name + ".py"))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


shell = load("shell-test")
KERNEL = {"aarch64": "dist/aarch64/Image", "armv7": "dist/armv7/zImage"}


def tool(*args):
    subprocess.run(args, check=True, stdout=subprocess.DEVNULL)


def media(work, files):
    """A FAT32 disk holding `files` (name -> path)."""
    path = os.path.join(work, "media.img")
    with open(path, "wb") as f:
        f.truncate(64 << 20)
    tool("mkfs.vfat", "-F", "32", path)
    for name, source in files.items():
        tool("mcopy", "-i", path, source, "::" + name)
    return path


def console(arch, work, disks):
    extra = ["-kernel", f"dist/{arch}/Boot"]
    for i, disk in enumerate(disks):
        extra += ["-drive", f"file={disk},format=raw,if=none,id=d{i}",
                  "-device", f"virtio-blk-device,drive=d{i}"]
    c = shell.Console(arch, work, extra)
    c.expect("> ")
    return c


def run(c, line, wanted):
    c.type(line + "\r")
    c.expect("\n")
    out = c.expect("> ")
    shell.check(f"{line}: {wanted}", wanted in out, out)


def status(boot):
    return subprocess.run(["python3", "tools/mkboot.py", "status", boot], check=True,
                          capture_output=True, text=True).stdout


def updates(arch, work):
    boot = os.path.join(work, "boot.img")
    root = os.path.join(work, "root.img")
    with open(root, "wb") as f:
        f.truncate(16 << 20)
    tool("python3", "tools/mkboot.py", "create", boot, "--arch", arch, KERNEL[arch])
    good = os.path.join(work, "good.void")
    tool("python3", "tools/mkboot.py", "pack", good, "--arch", arch, KERNEL[arch])
    with open(good, "rb") as f:
        data = bytearray(f.read())
    damaged = os.path.join(work, "damaged.void")
    data[700] ^= 1
    with open(damaged, "wb") as f:
        f.write(data)
    other = os.path.join(work, "other.void")
    wrong = "armv7" if arch == "aarch64" else "aarch64"
    tool("python3", "tools/mkboot.py", "pack", other, "--arch", wrong, KERNEL[arch])

    for files, wanted in (({}, "update: NO UPDATE FILE"),
                          ({"update.void": damaged}, "update: NOT A GOOD UPDATE"),
                          ({"update.void": other}, "update: NOT A GOOD UPDATE")):
        c = console(arch, work, [boot, root, media(work, files)])
        try:
            run(c, "update", wanted)
        finally:
            c.close()
    shell.check("a refused update leaves slot B empty", "slot B: priority=0" in status(boot), status(boot))

    c = console(arch, work, [boot, root, media(work, {"update.void": good})])
    try:
        run(c, "write home/mine keep", "")
        run(c, "update", "update: INSTALLED IN B")
        c.type("reboot\r")
        c.expect("boot: slot B")
        c.expect("boot: slot B marked good")
        c.expect("> ")
        shell.check("the update starts from slot B and is marked good", True)
        run(c, "cat home/mine", "keep")
        c.type("erase\r")
        c.expect("> ")
        run(c, "cat home/mine", "keep")
        c.type("erase everything\r")
        c.expect("erase: done")
        c.expect("> ")
        run(c, "cat home/mine", "not found")
        run(c, "pkg remove files", "permission denied")
        # And the next update goes back into A, leaving B to fall back on.
        run(c, "update", "update: INSTALLED IN A")
    finally:
        c.close()
    after = status(boot)
    shell.check("the running slot stays as the fallback",
                "slot B: priority=1 tries=0 successful=1" in after and "slot A: priority=2 tries=3" in after, after)


def main():
    p = argparse.ArgumentParser()
    p.add_argument("arch", choices=["aarch64", "armv7"])
    a = p.parse_args()
    os.chdir(os.path.join(HERE, ".."))
    with tempfile.TemporaryDirectory() as work:
        try:
            updates(a.arch, work)
        except shell.Failure as e:
            print("FAIL", e)
            sys.exit(1)
    print(f"update tests ({a.arch}): all passed")


if __name__ == "__main__":
    main()
