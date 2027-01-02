#!/usr/bin/env python3
"""Pack and read Android boot images (header versions 0 and 2, as in AOSP's bootimg.h).

  android-image.py pack OUT --kernel FILE [--like STOCK.img] [--dtb FILE]
  android-image.py show IMAGE
  android-image.py selftest

--like takes the page size, load addresses and header version from the phone's own boot
image, which is how they should be obtained: they differ between phones.

This only wraps a kernel in the container a bootloader reads. It does NOT make VOID OS
run on any phone: the kernel has drivers for QEMU's virtual machine only. Header versions
3 and 4 (phones launched with Android 11 or later) are recognised but not written yet.
"""
import argparse
import hashlib
import os
import struct
import sys

MAGIC = b"ANDROID!"
V0 = struct.Struct("<8s10I16s512s32s1024s")  # 1632 bytes
V1 = struct.Struct("<IQI")  # recovery dtbo size and offset, header size
V2 = struct.Struct("<IQ")  # dtb size and load address
DEFAULTS = {"version": 0, "page": 4096, "kernel": 0x10008000, "ramdisk": 0x11000000,
            "second": 0x10F00000, "tags": 0x10000100, "dtb": 0x11F00000}


class Bad(Exception):
    pass


def padded(data, page):
    return data + bytes(-len(data) % page)


def read(image):
    """The header of a boot image, as a dictionary; `kernel_data` and `dtb_data` too."""
    if len(image) < 48 or image[:8] != MAGIC:
        raise Bad("not an Android boot image")
    version = struct.unpack_from("<I", image, 40)[0]
    if version in (3, 4):
        return {"version": version, "page": 4096, "kernel_size": struct.unpack_from("<I", image, 8)[0]}
    if version > 2 or len(image) < V0.size:
        raise Bad(f"unsupported header version {version}")
    f = V0.unpack_from(image)
    h = {"kernel_size": f[1], "kernel": f[2], "ramdisk_size": f[3], "ramdisk": f[4],
         "second_size": f[5], "second": f[6], "tags": f[7], "page": f[8], "version": f[9],
         "dtb": DEFAULTS["dtb"], "dtb_size": 0, "recovery_size": 0}
    if h["page"] not in (2048, 4096, 8192, 16384):
        raise Bad(f"bad page size {h['page']}")
    if version >= 1:
        h["recovery_size"] = V1.unpack_from(image, V0.size)[0]
    if version == 2:
        h["dtb_size"], h["dtb"] = V2.unpack_from(image, V0.size + V1.size)
    at = h["page"]
    for name in ("kernel", "ramdisk", "second", "recovery", "dtb"):
        size = h[name + "_size"]
        if at + size > len(image):
            raise Bad(f"the {name} runs past the end of the file")
        h[name + "_data"] = image[at:at + size]
        at += len(padded(bytes(size), h["page"]))
    return h


def pack(kernel, like, dtb=b""):
    version, page = like["version"], like["page"]
    if version not in (0, 2):
        raise Bad(f"header version {version} cannot be written yet")
    if (version == 2) != bool(dtb):
        raise Bad("header version 2 needs --dtb, and version 0 cannot carry one")
    parts = [kernel, b"", b""] + ([b"", dtb] if version == 2 else [])
    digest = hashlib.sha1()
    for part in parts:
        digest.update(part)
        digest.update(struct.pack("<I", len(part)))
    header = V0.pack(MAGIC, len(kernel), like["kernel"], 0, like["ramdisk"], 0, like["second"],
                     like["tags"], page, version, 0, b"void", b"", digest.digest(), b"")
    if version == 2:
        header += V1.pack(0, 0, V0.size + V1.size + V2.size) + V2.pack(len(dtb), like["dtb"])
    return padded(header, page) + b"".join(padded(p, page) for p in parts)


def selftest():
    kernel, dtb = os.urandom(70000), os.urandom(3000)
    for version, page, extra in ((0, 2048, b""), (0, 4096, b""), (2, 4096, dtb)):
        like = dict(DEFAULTS, version=version, page=page, kernel=0x40080000)
        image = pack(kernel, like, extra)
        h = read(image)
        assert (h["kernel_data"], h["kernel"], h["page"], h["version"]) == (kernel, 0x40080000, page, version)
        assert h["dtb_data"] == extra and len(image) % page == 0
    for bad in (b"", b"ANDROID!" + bytes(2000), image[:page + 100]):
        try:
            read(bad)
        except Bad:
            continue
        raise AssertionError("a damaged image was accepted")
    print("android-image: selftest passed")


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("command", choices=["pack", "show", "selftest"])
    p.add_argument("path", nargs="?")
    p.add_argument("--kernel")
    p.add_argument("--like")
    p.add_argument("--dtb")
    a = p.parse_args()
    if a.command == "selftest":
        return selftest()
    if not a.path:
        p.error("which file?")

    def load(name):
        with open(name, "rb") as f:
            return f.read()

    if a.command == "show":
        for key, value in read(load(a.path)).items():
            if not key.endswith("_data"):
                print(f"{key}: {value:#x}" if key in ("kernel", "ramdisk", "second", "tags", "dtb")
                      else f"{key}: {value}")
        return None
    if not a.kernel:
        p.error("pack needs --kernel")
    like = read(load(a.like)) if a.like else DEFAULTS
    image = pack(load(a.kernel), like, load(a.dtb) if a.dtb else b"")
    with open(a.path, "xb") as f:
        f.write(image)
    print(f"wrote {a.path}, {len(image)} bytes, header version {like['version']}")
    return None


if __name__ == "__main__":
    try:
        main()
    except (Bad, OSError) as e:
        sys.exit(f"android-image: {e}")
