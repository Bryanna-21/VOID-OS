#!/usr/bin/env python3
"""Install, update, refuse and remove application packages in QEMU, first with a kernel that
has no signing key and then with one that does.

Usage: tools/package-test.py aarch64|armv7
Needs openssl, mkfs.vfat and mcopy. It rebuilds dist/ twice and leaves the keyless build.
"""
import argparse
import importlib.util
import os
import re
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))


def load(name, file):
    spec = importlib.util.spec_from_file_location(name, os.path.join(HERE, file))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


shell = load("shell_test", "shell-test.py")
Failure, check = shell.Failure, shell.check


def tool(*args, env=None):
    r = subprocess.run(args, capture_output=True, env=env)
    if r.returncode:
        raise Failure(f"{' '.join(args)}: {(r.stdout + r.stderr).decode(errors='replace')[-2000:]}")
    return r.stdout.decode()


def pack(arch, out, name, version=1, *more):
    elf = f"dist/{arch}/user/dice.elf"
    tool("cargo", "xtask", "pack", arch, elf, out, name, name.upper(), str(version), "data", *more)
    with open(out, "rb") as f:
        return bytearray(f.read())


def save(path, data):
    with open(path, "wb") as f:
        f.write(data)


def fat(path, files):
    if os.path.exists(path):
        os.remove(path)
    tool("mkfs.vfat", "-F", "32", "-s", "1", "-C", path, str(64 * 1024))
    for f in files:
        tool("mcopy", "-i", path, f, "::/" + os.path.basename(f))


class Session:
    """A booted shell with the given disks."""

    def __init__(self, arch, work, *images):
        extra = []
        for i, image in enumerate(images):
            extra += ["-drive", f"file={image},format=raw,if=none,id=d{i}",
                      "-device", f"virtio-blk-device,drive=d{i}"]
        self.c = shell.Console(arch, work, extra)
        self.c.expect("shell: recovery shell ready")
        self.c.expect("> ")
        # Whichever number the memory card was given.
        found = re.search(r"mnt/disk\d+/", self.run("ls"))
        if not found:
            raise Failure("the card was not mounted")
        self.card = found.group()

    def run(self, line, *wanted):
        self.c.type(line + "\r")
        self.c.expect("\n")
        out = self.c.expect("> ")
        for w in wanted:
            if w not in out:
                raise Failure(f"{line!r} did not print {w!r}: got {out!r}")
        return out

    def __enter__(self):
        return self

    def __exit__(self, *_):
        self.c.close()


def keyless(arch, work, root, card):
    p = lambda name: os.path.join(work, name)
    with Session(arch, work, root, card) as s:
        s.run("pkg install sys/samples/dice.vpk", "installed")
        s.run("pkg", "dice", "version 1")
        check("the sample package installs", True)
        s.run("run sys/pkg/dice", "sys/pkg/dice: ended with 2")
        check("an installed app starts, and with no handles gets nothing", True)
        s.run("write sys/pkg/dice x", "protected")
        s.run("rm sys/pkg/dice", "protected")
        check("no program can change an installed app by hand", True)
        s.run(f"pkg install {s.card}two.vpk", "installed")
        s.run("pkg", "version 2")
        check("a newer version updates it", True)
        s.run("pkg install sys/samples/dice.vpk", "a newer version is installed")
        check("an older version is refused", True)
        for bad in ("damaged.vpk", "otherarch.vpk", "short.vpk", "junk.vpk"):
            s.run(f"pkg install {s.card}{bad}", "not a program")
        check("damaged, cut off and wrong-processor packages are refused", True)
        for name in "abc":
            s.run(f"pkg install {s.card}{name}.vpk", "installed")
        s.run(f"pkg install {s.card}d.vpk", "no space")
        check("no more than four apps can be installed", True)
        s.run("pkg remove a", "removed")
        s.run(f"pkg install {s.card}d.vpk", "installed")
        s.run("pkg remove a", "not found")
        s.run("pkg remove ../shell", "invalid argument")
        check("removing an app makes room, and only apps can be removed", True)
    with Session(arch, work, root, card) as s:
        s.run("pkg", "dice", "version 2")
        check("installed apps survive a restart", True)


def keyed(arch, work, root, card):
    with Session(arch, work, root, card) as s:
        s.run("run sys/pkg/dice", "permission denied")
        check("an unsigned app installed earlier no longer starts", True)
        for name in ("dice", "b", "c", "d"):
            s.run(f"pkg remove {name}", "removed")
        s.run("pkg install sys/samples/dice.vpk", "installed")
        s.run("run sys/pkg/dice", "ended with 2")
        check("a signed package installs and starts", True)
        s.run(f"pkg install {s.card}signed.vpk", "installed")
        check("a signed update is accepted", True)
        for bad in ("unsigned.vpk", "stranger.vpk", "greedy.vpk"):
            s.run(f"pkg install {s.card}{bad}", "permission denied")
        check("unsigned, wrongly signed and altered packages are refused", True)


def build(arch, **extra):
    env = {k: v for k, v in os.environ.items()
           if k not in ("VOID_PACKAGE_KEY", "VOID_SIGNING_KEY")}
    tool("./build.sh", arch, env={**env, **extra})


def main():
    a = argparse.ArgumentParser()
    a.add_argument("arch", choices=["aarch64", "armv7"])
    arch = a.parse_args().arch
    os.chdir(os.path.join(HERE, ".."))
    other = "armv7" if arch == "aarch64" else "aarch64"
    with tempfile.TemporaryDirectory() as work:
        p = lambda name: os.path.join(work, name)
        try:
            build(arch)
            pack(arch, p("two.vpk"), "dice", 2)
            good = pack(arch, p("good.vpk"), "good")
            damaged = bytearray(good)
            damaged[-1] ^= 1
            save(p("damaged.vpk"), damaged)
            save(p("short.vpk"), good[:-100])
            save(p("junk.vpk"), b"not a package at all\n")
            wrong = bytearray(good)
            wrong[4] = 2 if arch == "aarch64" else 1
            save(p("otherarch.vpk"), wrong)
            for name in "abcd":
                pack(arch, p(f"{name}.vpk"), name)
            root, card = p("root.img"), p("card.img")
            with open(root, "wb") as f:
                f.truncate(16 << 20)
            fat(card, [p(n) for n in ("two.vpk", "damaged.vpk", "short.vpk", "junk.vpk",
                                      "otherarch.vpk", "a.vpk", "b.vpk", "c.vpk", "d.vpk")])
            keyless(arch, work, root, card)

            ours, theirs = p("key.pem"), p("other.pem")
            for key in (ours, theirs):
                tool("openssl", "genpkey", "-algorithm", "ed25519", "-out", key)
            public = tool("cargo", "xtask", "appkey", ours).strip().splitlines()[-1]
            build(arch, VOID_PACKAGE_KEY=public, VOID_SIGNING_KEY=ours)
            signed = pack(arch, p("signed.vpk"), "dice", 3, "--key", ours)
            pack(arch, p("unsigned.vpk"), "dice", 3)
            pack(arch, p("stranger.vpk"), "dice", 3, "--key", theirs)
            greedy = bytearray(signed)
            greedy[12] = 3  # now also asks for every file
            save(p("greedy.vpk"), greedy)
            fat(card, [p(n) for n in ("signed.vpk", "unsigned.vpk", "stranger.vpk",
                                      "greedy.vpk")])
            keyed(arch, work, root, card)
        except Failure as e:
            print("FAIL", e)
            sys.exit(1)
        finally:
            build(arch)
    print(f"package tests ({arch}): all passed")


if __name__ == "__main__":
    main()
