#!/usr/bin/env python3
"""The MPC5777C part file's [pins] section from the RM's embedded MPC5777C_System_IO_Definition.xlsx (V1.13; extract
it from MPC5777CRM.pdf's attachments). Prints TOML to paste over the section.

    python scripts/part_pins_mpc5777c.py MPC5777C_System_IO_Definition.xlsx > pins.toml

Each pad with a GPIO[n] function (the IO Signal Table sheet) is a pin named after the pad, n being its SIU PCR number:
- PCR n: 16 bits at SIU 0xC3F9_0040 + 2n, big-endian, so two to a word, the even one in the upper half. Fields (the
  SVD's, LSB numbering): WPS 0, WPE 1, ODE 5, IBE 8, OBE 9, PA from 10 (one to three bits, the sheet's PA width).
- GPDO n: one byte at 0xC3F9_0600 + n, PDO in bit 0; GPDI n: 0xC3F9_0E00 + n, PDI in bit 0. Not the GPDInL bytes at
  0xC3F9_0800 + n: those stop at pad 253 (the SVD's SIU_GPDInL, RM §8.2.15, against SIU_GPDIn §8.2.73), and on the
  DEVB (2026-12-05) every pad above 255 read 0 there, the EBI and eTPU C pads under either pull.
A pull is IBE with WPE (WPS for up), PA set to the GPIO function's value, OBE and ODE cleared; float is IBE alone; a
drive writes the level into GPDO first, then OBE and IBE. Pads whose GPIO is input only (GPI[n], the analog inputs)
are left out: there is nothing to drive. BOOTCFG0/1 have the role "boot" (sampled at reset).
"""

import sys

import openpyxl

SIU = 0xC3F9_0000
WPS, WPE, ODE, IBE, OBE = 1 << 0, 1 << 1, 1 << 5, 1 << 8, 1 << 9


def pads(path):
    wb = openpyxl.load_workbook(path, read_only=True, data_only=True)
    rows = list(wb["IO Signal Table"].iter_rows(values_only=True))
    hdr = next(i for i, r in enumerate(rows) if r[0] == "Pin Name")
    out, cur = [], None
    for r in rows[hdr + 1 :]:
        if r[0]:
            cur = {"name": str(r[0]).strip(), "pcr": r[1], "b516": r[9], "funcs": []}
            out.append(cur)
        if cur is not None and r[3]:
            cur["funcs"].append((r[2], str(r[3]).strip(), r[6]))
    return out


def half(n):
    """the PCR's word and its shift in it"""
    a = SIU + 0x40 + 2 * n
    return a & ~3, 16 if a & 2 == 0 else 0


def byte(base, n):
    a = base + n
    return a & ~3, 8 * (3 - (a & 3))


def op(addr, mask, value):
    return "{ addr = 0x%08X, mask = 0x%08X, value = 0x%08X }" % (addr, mask, value)


def main():
    pins, gpdo, pcrs = [], set(), set()
    for p in pads(sys.argv[1]):
        g = [f for f in p["funcs"] if f[1].startswith("GPIO[")]
        if not g or p["b516"] in (None, "", "-"):
            continue
        pa, _, _ = g[0]
        n = int(p["pcr"])
        if str(pa).startswith("0b"):
            width, pav = len(pa) - 2, int(pa, 2)
        else:
            width, pav = 0, 0
        pmask = ((1 << width) - 1) << 10
        w, sh = half(n)
        mode = (pmask | OBE | IBE | ODE | WPE | WPS) << sh
        pv = (pav << 10) << sh
        ow, osh = byte(SIU + 0x600, n)
        iw, ish = byte(SIU + 0xE00, n)
        gpdo.add(ow)
        pcrs.add(w)
        name = p["name"]
        lines = [
            "[[pins.pin]]",
            f'name = "{name}"',
            f"read = 0x{iw:08X}",
            f"bit = {ish}",
            f"pull_up = [{op(w, mode, pv | (IBE | WPE | WPS) << sh)}]",
            f"pull_down = [{op(w, mode, pv | (IBE | WPE) << sh)}]",
            f"float = [{op(w, mode, pv | IBE << sh)}]",
            f"drive_high = [{op(ow, 1 << osh, 1 << osh)}, {op(w, mode, pv | (OBE | IBE) << sh)}]",
            f"drive_low = [{op(ow, 1 << osh, 0)}, {op(w, mode, pv | (OBE | IBE) << sh)}]",
        ]
        if name in ("BOOTCFG0", "BOOTCFG1"):
            lines.append('roles = ["boot"]')
        pins.append((n, "\n".join(lines)))
    regs = sorted(gpdo) + sorted(pcrs)
    print("registers = [")
    for i in range(0, len(regs), 6):
        print("    " + ", ".join("0x%08X" % r for r in regs[i : i + 6]) + ",")
    print("]")
    print()
    for _, t in sorted(pins):
        print(t)
        print()
    print(f"# {len(pins)} pins", file=sys.stderr)


if __name__ == "__main__":
    main()
