"""stub image JSON for `dory e200 stub` from a CodeWarrior S-record and map file.

usage: stub_image.py FILE.mot FILE.MAP OUT.json EXPORT...
The image is the S-record's bytes from its lowest address, then a se_illegal (0x0000) as the stop that IAC1
halts the return on. The stack is the 1 KB above the image's link area (stub.lcf), the exports' addresses
come from the map.
"""
import json, re, sys

mot, mapf, out, exports = sys.argv[1], sys.argv[2], sys.argv[3], sys.argv[4:]
mem = {}
for line in open(mot):
    line = line.strip()
    if line[:2] not in ("S1", "S2", "S3"):
        continue
    alen = {"S1": 2, "S2": 3, "S3": 4}[line[:2]]
    b = bytes.fromhex(line[2:])
    addr = int.from_bytes(b[1:1 + alen], "big")
    for i, x in enumerate(b[1 + alen:-1]):
        mem[addr + i] = x
lo, hi = min(mem), max(mem) + 1
img = bytes(mem.get(a, 0) for a in range(lo, hi))
if len(img) % 2:
    img += b"\0"
stop = lo + len(img)
img += b"\0\0"
text = open(mapf, errors="replace").read()
def sym(n):
    m = re.search(r"^\s*([0-9a-fA-F]{8})\s+[0-9a-fA-F]+\s+([0-9a-fA-F]{8})?.*\b" + re.escape(n) + r"\b", text, re.M)
    if not m:
        m = re.search(r"\b" + re.escape(n) + r"\s+([0-9a-fA-F]{8})\b", text)
    if not m:
        sys.exit(f"{n} not in {mapf}")
    return int(m.group(1), 16)
funcs = {}
for e in exports:
    # a section layout line: offset, size, virtual address, file offset, alignment, symbol, file
    m = re.search(r"^\s+[0-9a-f]{8}\s+[0-9a-f]{6}\s+([0-9a-f]{8})\s+[0-9a-f]{8}\s+\d+\s+" + re.escape(e) + r"\s", text, re.M)
    if not m:
        sys.exit(f"export {e} not found in {mapf}")
    funcs[e] = {"addr": hex(int(m.group(1), 16))}
bss = re.search(r"__BSS_START\s+([0-9a-f]{8})", text)
bss_end = re.search(r"__BSS_END\s+([0-9a-f]{8})", text)
zf = int(bss.group(1), 16) if bss else stop + 2
zl = (int(bss_end.group(1), 16) - zf) if bss and bss_end else 0
json.dump({"part": "mpc5606bk", "load": hex(lo), "bytes": img.hex(), "zero_from": hex(zf), "zero_len": zl,
           "stop": hex(stop), "stack_top": "0x40011000", "functions": funcs}, open(out, "w"), indent=1)
print(f"{out}: {len(img)} bytes at {lo:#x}, stop {stop:#x}, " + ", ".join(f"{k} {v['addr']}" for k, v in funcs.items()))
