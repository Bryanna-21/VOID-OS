#!/usr/bin/env python3
"""Create and update Nebula boot disks. Format: src/bootfmt.rs.

  mkboot.py create DISK --arch aarch64|armv7 KERNEL      new disk, KERNEL in slot A
  mkboot.py update DISK --arch aarch64|armv7 KERNEL      KERNEL into the spare slot
  mkboot.py status DISK
"""
import argparse
import hashlib
import struct
import sys

SECTOR = 512
SLOT_SECTORS = 16384
MAX_IMAGE = (SLOT_SECTORS - 1) * SECTOR
ARCHES = {"aarch64": 1, "armv7": 2}
TRIES = 3


def slot_start(slot):
    return 2048 + slot * SLOT_SECTORS


def read_control(f):
    best = None
    for sector in (1, 2):
        f.seek(sector * SECTOR)
        b = f.read(SECTOR)
        if b[:4] != b"NBCT" or hashlib.sha256(b[:-32]).digest() != b[-32:]:
            continue
        seq = struct.unpack_from("<I", b, 4)[0]
        if best is None or seq > best["sequence"]:
            best = {"sequence": seq, "last": b[16],
                    "slots": [list(b[8 + i * 4:11 + i * 4]) for i in (0, 1)]}
    if best is None:
        sys.exit("not a boot disk, or both control blocks are damaged")
    return best


def write_control(f, c):
    c["sequence"] += 1
    b = bytearray(SECTOR)
    b[:4] = b"NBCT"
    struct.pack_into("<I", b, 4, c["sequence"])
    for i, slot in enumerate(c["slots"]):
        b[8 + i * 4:11 + i * 4] = bytes(slot)
    b[16] = c["last"]
    b[-32:] = hashlib.sha256(b[:-32]).digest()
    f.seek((1 + c["sequence"] % 2) * SECTOR)
    f.write(b)


def write_image(f, slot, arch, path):
    with open(path, "rb") as k:
        data = k.read()
    if not 0 < len(data) <= MAX_IMAGE:
        sys.exit(f"{path}: size {len(data)} does not fit a slot")
    header = struct.pack("<4sIII32s", b"NBIM", 1, ARCHES[arch], len(data),
                         hashlib.sha256(data).digest())
    f.seek(slot_start(slot) * SECTOR)
    f.write(header.ljust(SECTOR, b"\0") + data)


def main():
    p = argparse.ArgumentParser(description=__doc__,
                                formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("command", choices=["create", "update", "status"])
    p.add_argument("disk")
    p.add_argument("kernel", nargs="?")
    p.add_argument("--arch", choices=ARCHES)
    a = p.parse_args()
    if a.command != "status" and not (a.kernel and a.arch):
        p.error("create and update need KERNEL and --arch")

    if a.command == "create":
        with open(a.disk, "xb") as f:
            f.truncate(slot_start(2) * SECTOR)
            f.write(struct.pack("<4sI", b"NBBD", 1))
            write_image(f, 0, a.arch, a.kernel)
            write_control(f, {"sequence": 0, "last": 0,
                              "slots": [[1, TRIES, 0], [0, 0, 0]]})
        return
    with open(a.disk, "r+b" if a.command == "update" else "rb") as f:
        c = read_control(f)
        if a.command == "update":
            # Keep a slot that is known to work; overwrite the other.
            good = [i for i in (0, 1) if c["slots"][i][0] and c["slots"][i][2]]
            if not good:
                sys.exit("no slot has booted successfully yet; refusing to overwrite one")
            keep = max(good, key=lambda i: c["slots"][i][0])
            spare = 1 - keep
            # Disable first, so that an interrupted write is never tried.
            c["slots"][spare] = [0, 0, 0]
            write_control(f, c)
            f.flush()
            write_image(f, spare, a.arch, a.kernel)
            f.flush()
            c["slots"][keep][0] = 1
            c["slots"][spare] = [2, TRIES, 0]
            write_control(f, c)
        for name, (priority, tries, ok) in zip("AB", c["slots"]):
            print(f"slot {name}: priority={priority} tries={tries} successful={ok}")


if __name__ == "__main__":
    try:
        main()
    except FileExistsError as e:
        sys.exit(f"{e.filename} already exists")
