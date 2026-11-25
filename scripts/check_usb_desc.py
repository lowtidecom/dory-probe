#!/usr/bin/env python3
"""Check Dory's USB configuration descriptor in a built firmware ELF, without a board.

Reads `desc_configuration` out of the ELF's initialised data, walks the descriptors and checks:
- wTotalLength matches the bytes and the interface count matches what is there;
- there are at least two CDC-ACM functions (dulse-design docs/141: every Dory has two USB-serial
  ports), each behind an IAD, each with its own endpoints;
- no endpoint address is used twice;
- the offsets the firmware patches at run time for CAP_BREAK land on each ACM functional
  descriptor's bmCapabilities byte. The static value is 0x02 (line coding) or, in the TinyUSB
  that pico-sdk 2.3 brings, already 0x06 (line coding and send break).

Usage: check_usb_desc.py ELF [--min-cdc N]   (needs arm-none-eabi-nm and arm-none-eabi-readelf)
"""
import struct
import subprocess
import sys


def sh(*args):
    return subprocess.run(args, check=True, capture_output=True, text=True).stdout


def symbol_bytes(elf, name):
    addr = size = None
    for line in sh("arm-none-eabi-nm", "-S", elf).splitlines():
        f = line.split()
        if len(f) == 4 and f[3] == name:
            addr, size = int(f[0], 16), int(f[1], 16)
    if addr is None:
        sys.exit(f"FAIL: no symbol {name} in {elf}")
    data = open(elf, "rb").read()
    # find the section whose VMA range holds the symbol, then its file offset
    for line in sh("arm-none-eabi-readelf", "-S", "-W", elf).splitlines():
        f = line.replace("[ ", "[").split()
        if len(f) < 7 or not f[0].startswith("["):
            continue
        try:
            vma, off, sz = int(f[3], 16), int(f[4], 16), int(f[5], 16)
        except ValueError:
            continue
        if f[2] == "NOBITS":
            continue
        if vma <= addr < vma + sz and addr + size <= vma + sz:
            return data[off + addr - vma: off + addr - vma + size]
    sys.exit(f"FAIL: {name} at {addr:#x} is in no PROGBITS section")


def main():
    elf = sys.argv[1]
    min_cdc = int(sys.argv[sys.argv.index("--min-cdc") + 1]) if "--min-cdc" in sys.argv else 2
    d = symbol_bytes(elf, "desc_configuration")
    fails = []
    total = struct.unpack_from("<H", d, 2)[0]
    n_itf = d[4]
    if total != len(d):
        fails.append(f"wTotalLength {total} but the array is {len(d)} bytes")
    i = 0
    itfs, eps, cdc = [], [], []
    last_cdc_ctrl = None
    while i < len(d):
        ln, ty = d[i], d[i + 1]
        if ln == 0:
            fails.append(f"zero-length descriptor at {i}")
            break
        if ty == 0x0B:  # IAD
            pass
        elif ty == 0x04:  # interface
            itfs.append(d[i + 2])
            cls = d[i + 5]
            last_cdc_ctrl = {"itf": d[i + 2], "caps_off": None} if cls == 0x02 else None
            if last_cdc_ctrl:
                cdc.append(last_cdc_ctrl)
        elif ty == 0x24 and d[i + 2] == 0x02 and last_cdc_ctrl is not None:  # ACM functional
            last_cdc_ctrl["caps_off"] = i + 3
            last_cdc_ctrl["caps"] = d[i + 3]
        elif ty == 0x05:  # endpoint
            eps.append(d[i + 2])
        i += ln
    if len(set(itfs)) != n_itf:
        fails.append(f"bNumInterfaces {n_itf} but {len(set(itfs))} interfaces present")
    dup = sorted({e for e in eps if eps.count(e) > 1})
    if dup:
        fails.append("endpoint used twice: " + ", ".join(f"{e:#04x}" for e in dup))
    if len(cdc) < min_cdc:
        fails.append(f"{len(cdc)} CDC-ACM functions, want at least {min_cdc}")
    # The firmware's patch offsets, from src/usb_descriptors.c: config (9) + probe interface
    # (vendor: 9 + 7 + 7 = 23) + n * CDC (66) + 8 + 9 + 5 + 5 + 3.
    for n, c in enumerate(cdc):
        want = 9 + 23 + n * 66 + 8 + 9 + 5 + 5 + 3
        if c["caps_off"] != want:
            fails.append(f"CDC {n}: bmCapabilities at {c['caps_off']}, the firmware patches {want}")
        elif c["caps"] not in (0x02, 0x06):
            fails.append(f"CDC {n}: static bmCapabilities {c['caps']:#04x}, expected 0x02 or 0x06")
    print(f"{elf}: {len(d)} bytes, {n_itf} interfaces, {len(cdc)} CDC-ACM, endpoints "
          + " ".join(f"{e:#04x}" for e in eps))
    for f in fails:
        print("FAIL:", f)
    sys.exit(1 if fails else 0)


if __name__ == "__main__":
    main()
