#!/usr/bin/env python3
"""Boot with FAT32, ext2, partitioned, blank and foreign disks, on virtio, SD and UFS, use
them from the shell, then check them with the Linux tools.

Usage: tools/disk-test.py aarch64|armv7     (run ./build.sh first)
Needs dosfstools, mtools, e2fsprogs and sfdisk.
"""
import argparse
import datetime
import importlib.util
import os
import re
import subprocess
import sys
import tempfile

here = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location("shell_test", os.path.join(here, "shell-test.py"))
shell_test = importlib.util.module_from_spec(spec)
spec.loader.exec_module(shell_test)
Console, Failure, check = shell_test.Console, shell_test.Failure, shell_test.check

os.environ["PATH"] += ":/usr/sbin:/sbin"
os.environ["MTOOLS_SKIP_CHECK"] = "1"
MIB = 1 << 20


def tool(*args, **kw):
    r = subprocess.run(args, capture_output=True, **kw)
    if r.returncode:
        raise Failure(f"{' '.join(args)}: {(r.stdout + r.stderr).decode(errors='replace')}")
    return r.stdout


def blank(path, mib):
    with open(path, "wb") as f:
        f.truncate(mib * MIB)


def fat(path, mib, work, files):
    if os.path.exists(path):
        os.remove(path)
    tool("mkfs.vfat", "-F", "32", "-s", "1", "-C", path, str(mib * 1024))
    for name, data in files.items():
        source = os.path.join(work, "source")
        with open(source, "wb") as f:
            f.write(data)
        tool("mcopy", "-i", path, source, "::/" + name)


def ext2(path, mib, work, files):
    root = tempfile.mkdtemp(dir=work)
    for name, data in files.items():
        with open(os.path.join(root, name), "wb") as f:
            f.write(data)
    blank(path, mib)
    tool("mke2fs", "-q", "-F", "-t", "ext2", "-d", root, path)


def disks(arch, work):
    path = lambda n: os.path.join(work, n)
    with open(f"dist/{arch}/user/probe.elf", "rb") as f:
        probe = f.read()
    blank(path("root.img"), 16)
    fat(path("fat.img"), 40, work, {"from-fat.txt": b"written by linux\n", "probe": probe})
    ext2(path("ext.img"), 8, work, {"from-ext2.txt": b"an ext2 file\n"})

    # One disk with a GPT and two partitions.
    blank(path("gpt.img"), 56)
    tool("sfdisk", "-q", path("gpt.img"),
         input=b"label: gpt\nstart=2048, size=81920\nstart=83968, size=16384\n")
    fat(path("p1.img"), 40, work, {"part-one.txt": b"first partition\n"})
    ext2(path("p2.img"), 8, work, {"part-two.txt": b"second partition\n"})
    with open(path("gpt.img"), "r+b") as f:
        for part, start in (("p1.img", 2048), ("p2.img", 83968)):
            f.seek(start * 512)
            with open(path(part), "rb") as p:
                f.write(p.read())

    # Data with an empty first sector, in a format the system does not know.
    blank(path("foreign.img"), 4)
    with open(path("foreign.img"), "r+b") as f:
        f.seek(32 * 1024)
        f.write(b"somebody's data")


def attach(work, names):
    args = []
    for i, name in enumerate(names):
        args += ["-drive", f"file={os.path.join(work, name)},format=raw,if=none,id=d{i}",
                 "-device", f"virtio-blk-device,drive=d{i}"]
    return args


def drive(work, name, ident):
    return ["-drive", f"file={os.path.join(work, name)},format=raw,if=none,id={ident}"]


def sd_card(work, name):
    return (["-device", "sdhci-pci", *drive(work, name, "sd"), "-device", "sd-card,drive=sd"])


def ufs(work, name, bus=""):
    return (["-device", "ufs,id=ufs0" + bus, *drive(work, name, "u0"),
             "-device", "ufs-lu,drive=u0,bus=ufs0"])


def pci(arch):
    # 32-bit ARM cannot reach the PCIe configuration space where QEMU puts it by default.
    return ["-machine", "highmem=off"] if arch == "armv7" else []


def session(arch, work, names, body, extra=()):
    c = Console(arch, work, [*attach(work, names), *extra])
    try:
        c.expect("shell: recovery shell ready")
        c.expect("> ")

        def run(line, *wanted):
            c.type(line + "\r")
            c.expect("\n")
            out = ""
            for w in wanted:
                out += c.expect(w) + w
            return out + c.expect("> ")

        body(c, run)
        bad = [w for w in ("PANIC", "FATAL", "[FAIL]") if w in c.log]
        check("no panics or failures", not bad, str(bad))
    except Failure:
        print(c.log[-3000:])
        raise
    finally:
        c.close()


def first(c, run):
    check("the blank disk became the root", "storage: virtio disk" in c.log, c.log)
    check("four volumes are mounted", len(re.findall(r"volume at mnt/disk\d", c.log)) == 4, c.log)
    check("the foreign disk is reported as left alone", "left untouched" in c.log, c.log)
    listing = run("ls")

    def where(name):
        m = re.search(rf"^(mnt/disk\d)/{re.escape(name)}$", listing, re.M)
        check(f"ls shows {name}", bool(m), listing)
        return m.group(1)

    volumes = {n: where(n) for n in
               ("from-fat.txt", "from-ext2.txt", "part-one.txt", "part-two.txt")}
    run(f"cat {volumes['from-fat.txt']}/from-fat.txt", "written by linux")
    run(f"cat {volumes['from-ext2.txt']}/from-ext2.txt", "an ext2 file")
    run(f"cat {volumes['part-one.txt']}/part-one.txt", "first partition")
    run(f"cat {volumes['part-two.txt']}/part-two.txt", "second partition")
    check("files written by Linux are read", True)
    run(f"run {volumes['from-fat.txt']}/probe", "probe: ended with 100")
    check("a program runs from FAT32", True)
    for name, volume in volumes.items():
        run(f"write {volume}/made-by-nebula.txt hello from {name}")
        run(f"cat {volume}/made-by-nebula.txt", f"hello from {name}")
        run(f"rm {volume}/{name}")
    run("write home/kept still here")
    check("files are written and removed on every volume", True)
    first.volumes = volumes


def phone_storage(arch, work):
    """SD cards and UFS, the storage a phone has, on the PCIe bus."""
    path = lambda n: os.path.join(work, n)
    blank(path("root2.img"), 16)
    fat(path("sd.img"), 64, work, {"on-the-card.txt": b"small card\n"})
    ext2(path("ufs.img"), 64, work, {"on-ufs.txt": b"ufs storage\n"})
    names = {"sd.img": "on-the-card.txt", "ufs.img": "on-ufs.txt"}
    big = os.urandom(300_000).hex().encode()

    def use(c, run):
        check("the SD card is found", "pci: SD card, 64 MiB" in c.log, c.log)
        check("the UFS disk is found", "pci: UFS, 64 MiB" in c.log, c.log)
        listing = run("ls")
        for image, name in names.items():
            m = re.search(rf"^(mnt/disk\d)/{name}$", listing, re.M)
            check(f"ls shows {name}", bool(m), listing)
            use.volumes[image] = m.group(1)
        run(f"cat {use.volumes['sd.img']}/on-the-card.txt", "small card")
        run(f"cat {use.volumes['ufs.img']}/on-ufs.txt", "ufs storage")
        for volume in use.volumes.values():
            run(f"write {volume}/made-by-nebula.txt hello from {volume}")
            run(f"cat {volume}/made-by-nebula.txt", f"hello from {volume}")
        check("files are read and written on both", True)
        for volume in use.volumes.values():
            run(f"write {volume}/r.txt moving")
            run(f"mkdir {volume}/new")
            run(f"mv {volume}/r.txt {volume}/new/moved.txt")
            run(f"cp {volume}/new/moved.txt {volume}/new/copy.txt")
            run(f"cat {volume}/new/copy.txt", "moving")
            run(f"cat {volume}/r.txt", "not found")
        check("folders are made and files moved and copied on both", True)

    use.volumes = {}
    extra = [*pci(arch), *sd_card(work, "sd.img"), *ufs(work, "ufs.img")]
    session(arch, work, ["root2.img"], use, extra)
    for image, tool_args in (("sd.img", ("fsck.vfat", "-n")), ("ufs.img", ("e2fsck", "-f", "-n"))):
        tool(*tool_args, path(image))
        volume = use.volumes[image]
        if image == "sd.img":
            text = tool("mcopy", "-i", path(image), "::/made-by-nebula.txt", "-")
        else:
            text = tool("debugfs", "-R", "cat /made-by-nebula.txt", path(image))
        check(f"{image}: Linux reads the new file", text == f"hello from {volume}".encode(), text)
        for name in ("moved.txt", "copy.txt"):
            if image == "sd.img":
                text = tool("mcopy", "-i", path(image), f"::/new/{name}", "-")
            else:
                text = tool("debugfs", "-R", f"cat /new/{name}", path(image))
            check(f"{image}: Linux reads new/{name}", text == b"moving", text)
        if image == "sd.img":
            listed = tool("mdir", "-i", path(image), "::/made-by-nebula.txt").decode()
            now = datetime.datetime.now(datetime.timezone.utc)
            days = {f"{d:%Y-%m-%d}" for d in (now, now - datetime.timedelta(hours=1))}
            check("the new file carries today's date", any(d in listed for d in days), listed)

    # A card over 2 GiB is addressed by block, not by byte; and UFS behind a bridge.
    ext2(path("big.img"), 4096, work, {"on-big-card.txt": b"big card\n"})
    fat(path("behind.img"), 64, work, {"behind.txt": b"behind a bridge\n"})

    def bridged(c, run):
        check("the 4 GiB card is found", "pci: SD card, 4096 MiB" in c.log, c.log)
        check("UFS behind a bridge is found", "pci: UFS, 64 MiB" in c.log, c.log)
        listing = run("ls")
        for name, text in (("on-big-card.txt", "big card"), ("behind.txt", "behind a bridge")):
            m = re.search(rf"^(mnt/disk\d)/{name}$", listing, re.M)
            check(f"ls shows {name}", bool(m), listing)
            run(f"cat {m.group(1)}/{name}", text)
            run(f"write {m.group(1)}/made-by-nebula.txt new")
        check("both are read and written", True)

    extra = [*pci(arch), *sd_card(work, "big.img"), "-device", "pci-bridge,id=br,chassis_nr=1",
             *ufs(work, "behind.img", ",bus=br,addr=1")]
    session(arch, work, ["root2.img"], bridged, extra)
    tool("e2fsck", "-f", "-n", path("big.img"))
    tool("fsck.vfat", "-n", path("behind.img"))

    # A blank card is not the system's to format.
    blank(path("empty.img"), 64)

    def untouched(c, run):
        check("a blank card is not made the root", "RAM disk" in c.log, c.log)

    session(arch, work, [], untouched, [*pci(arch), *sd_card(work, "empty.img")])
    with open(path("empty.img"), "rb") as f:
        check("the blank card is unchanged", not any(f.read()))


def verify(work):
    path = lambda n: os.path.join(work, n)
    with open(path("gpt.img"), "rb") as f:
        for part, start, sectors in (("p1.img", 2048, 81920), ("p2.img", 83968, 16384)):
            f.seek(start * 512)
            with open(path(part), "wb") as p:
                p.write(f.read(sectors * 512))
    for image, gone in (("fat.img", "from-fat.txt"), ("p1.img", "part-one.txt")):
        tool("fsck.vfat", "-n", path(image))
        text = tool("mcopy", "-i", path(image), "::/made-by-nebula.txt", "-")
        check(f"{image}: Linux reads the new file", text == f"hello from {gone}".encode(), text)
    for image, gone in (("ext.img", "from-ext2.txt"), ("p2.img", "part-two.txt")):
        tool("e2fsck", "-f", "-n", path(image))
        text = tool("debugfs", "-R", "cat /made-by-nebula.txt", path(image))
        check(f"{image}: Linux reads the new file", text == f"hello from {gone}".encode(), text)
    check("fsck passes on every volume", True)


def main():
    p = argparse.ArgumentParser()
    p.add_argument("arch", choices=["aarch64", "armv7"])
    arch = p.parse_args().arch
    os.chdir(os.path.join(here, ".."))
    with tempfile.TemporaryDirectory() as work:
        try:
            disks(arch, work)
            with open(os.path.join(work, "foreign.img"), "rb") as f:
                foreign = f.read()
            names = ["root.img", "fat.img", "ext.img", "gpt.img", "foreign.img"]
            session(arch, work, names, first)
            verify(work)
            with open(os.path.join(work, "foreign.img"), "rb") as f:
                check("the foreign disk is byte for byte unchanged", f.read() == foreign)

            def second(c, run):
                run("cat home/kept", "still here")
                check("the root filesystem survives a reboot", True)

            session(arch, work, names, second)

            # A single ext2 disk and nothing blank: it must be mounted, never formatted.
            ext2(os.path.join(work, "only.img"), 8, work, {"precious.txt": b"keep me\n"})

            def third(c, run):
                run("cat mnt/disk1/precious.txt", "keep me")
                check("a lone ext2 disk is mounted, not formatted", "RAM disk" in c.log, c.log)

            session(arch, work, ["only.img"], third)
            tool("e2fsck", "-f", "-n", os.path.join(work, "only.img"))
            phone_storage(arch, work)
        except Failure as e:
            print("FAIL", e)
            sys.exit(1)
    print(f"disk tests ({arch}): all passed")


if __name__ == "__main__":
    main()
