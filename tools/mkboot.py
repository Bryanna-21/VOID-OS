#!/usr/bin/env python3
"""Create and update Nebula boot disks. Format: kernel/src/bootfmt.rs.

  mkboot.py create DISK --arch aarch64|armv7 KERNEL      new disk, KERNEL in slot A
  mkboot.py update DISK --arch aarch64|armv7 KERNEL      KERNEL into the spare slot
  mkboot.py pack FILE --arch aarch64|armv7 KERNEL        an update file for the phone
  mkboot.py status DISK
  mkboot.py keygen KEY.pem                                new signing key (keep it private)
  mkboot.py pubkey KEY.pem                                hex to build the loader with

create, update and pack take --key KEY.pem to sign the image.
"""
import argparse
import hashlib
import os
import struct
import subprocess
import sys
import tempfile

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


def openssl(*args):
    try:
        return subprocess.run(["openssl", *args], check=True, capture_output=True).stdout
    except FileNotFoundError:
        sys.exit("signing needs the openssl command")
    except subprocess.CalledProcessError as e:
        sys.exit("openssl failed: " + e.stderr.decode(errors="replace").strip())


def public_key(key):
    der = openssl("pkey", "-in", key, "-pubout", "-outform", "DER")
    if len(der) != 44 or der[:12] != bytes.fromhex("302a300506032b6570032100"):
        sys.exit(f"{key}: not an Ed25519 private key")
    return der[12:]


def sign(key, message):
    public_key(key)
    with tempfile.TemporaryDirectory() as d:
        m = os.path.join(d, "message")
        with open(m, "wb") as f:
            f.write(message)
        return openssl("pkeyutl", "-sign", "-rawin", "-inkey", key, "-in", m)


def write_image(f, slot, arch, path, key):
    with open(path, "rb") as k:
        data = k.read()
    if not 0 < len(data) <= MAX_IMAGE:
        sys.exit(f"{path}: size {len(data)} does not fit a slot")
    digest = hashlib.sha256(data).digest()
    signature = bytes(64)
    if key:
        signature = sign(key, b"NEBULA-IMAGE-V1"
                         + struct.pack("<II32s", ARCHES[arch], len(data), digest))
    header = struct.pack("<4sIII32s64s", b"NBIM", 1, ARCHES[arch], len(data),
                         digest, signature)
    f.seek(slot_start(slot) * SECTOR)
    f.write(header.ljust(SECTOR, b"\0") + data)


def main():
    p = argparse.ArgumentParser(description=__doc__,
                                formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("command", choices=["create", "update", "pack", "status", "keygen", "pubkey"])
    p.add_argument("disk", help="disk image, or the key file for keygen/pubkey")
    p.add_argument("kernel", nargs="?")
    p.add_argument("--arch", choices=ARCHES)
    p.add_argument("--key")
    # Intermixed: before Python 3.13, parse_args() rejects "DISK --arch X KERNEL".
    a = p.parse_intermixed_args()
    if a.command == "keygen":
        if os.path.exists(a.disk):
            sys.exit(f"{a.disk} already exists")
        os.umask(0o077)
        openssl("genpkey", "-algorithm", "ed25519", "-out", a.disk)
        return
    if a.command == "pubkey":
        print(public_key(a.disk).hex())
        return
    if a.command != "status" and not (a.kernel and a.arch):
        p.error("create, update and pack need KERNEL and --arch")

    if a.key:
        public_key(a.key)  # fail before the disk is touched
    if a.command == "pack":
        # An update file is what a slot holds: a header sector, then the image.
        with tempfile.TemporaryFile() as f:
            write_image(f, 0, a.arch, a.kernel, a.key)
            f.seek(slot_start(0) * SECTOR)
            data = f.read()
        with open(a.disk, "wb") as out:
            out.write(data[:SECTOR + struct.unpack_from("<I", data, 12)[0]])
        return
    if a.command == "create":
        with open(a.disk, "xb") as f:
            f.truncate(slot_start(2) * SECTOR)
            f.write(struct.pack("<4sI", b"NBBD", 1))
            write_image(f, 0, a.arch, a.kernel, a.key)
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
            write_image(f, spare, a.arch, a.kernel, a.key)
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
