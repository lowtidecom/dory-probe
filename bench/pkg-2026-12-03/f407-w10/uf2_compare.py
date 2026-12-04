"""uf2_compare.py IMAGE.uf2 CURRENT.UF2: does the flash (the boot ROM's CURRENT.UF2) hold IMAGE's bytes at
IMAGE's addresses? Prints the blocks that match and the first that doesn't."""
import struct, sys

def blocks(path):
    b = open(path, "rb").read()
    out = {}
    for o in range(0, len(b) - 511, 512):
        m0, m1, flags, addr, size = struct.unpack_from("<IIIII", b, o)
        if m0 != 0x0A324655 or m1 != 0x9E5D5157:
            continue
        if flags & 1:  # not main flash
            continue
        out[addr] = b[o + 32:o + 32 + size]
    return out

img, cur = blocks(sys.argv[1]), blocks(sys.argv[2])
good = bad = missing = 0
first = None
for a, d in sorted(img.items()):
    c = cur.get(a)
    if c is None:
        missing += 1
    elif c[:len(d)] == d:
        good += 1
    else:
        bad += 1
        first = first or a
print(f"{sys.argv[1]}: {len(img)} blocks; flash matches {good}, differs {bad}, not in CURRENT.UF2 {missing}" + (f"; first differs at {first:#x}" if first else ""))
