#!/usr/bin/env python3
"""A package file for dory (dulse-design docs/152 W8, `parts/packages/*.toml`) from a data sheet's pin table.

Each pad's number and name come from the data sheet; the kind (io, supply, ground, reset, ...) is worked out from
the name by the rules in `kind()`. Nothing here is checked against a BSDL: `dory pkg show --bsdl FILE` does that.

Two readers, by what the data sheet has:

  table   ST's "pin and ball definitions" table, read with pymupdf's table finder from the PDF (--pdf) or from a
          dulse vendor-docs ingest's pages.pkl (--pkl, the tables it kept). --cols is the number of pin-number
          columns, --col the package's, --name the pin-name column, --type the pin-type column.
  figure  An LQFP pinout drawing (NXP's): each pin number's label is the text beside it on its side of the package.

    python -I scripts/package_from_ds.py table --pdf DS8626.pdf --pages 49-61 --cols 6 --col 2 --name 6 --type 7 \
        --pads 100 --part stm32f40x --package lqfp100 --body 14 --pitch 0.5 --cite "..." > parts/packages/stm32f40x-lqfp100.toml
    python -I scripts/package_from_ds.py figure --pdf MPC5606B.pdf --page 5 --pads 144 ...

Needs pymupdf (pip --user) for --pdf.
"""

import argparse
import json
import re
import sys


def clean(s):
    s = (s or "").replace("\n_\n", "_").replace("\n", " ")
    return re.sub(r"\s+", " ", s).strip()


def table_rows(a):
    lo, hi = map(int, a.pages.split("-"))
    rows = []
    if a.pkl:
        import pickle

        p = pickle.load(open(a.pkl, "rb"))
        for j in range(lo - 1, hi):
            for _bbox, tab in p["tables"][j]:
                rows += tab
    else:
        import pymupdf

        d = pymupdf.open(a.pdf)
        for j in range(lo - 1, hi):
            for t in d[j].find_tables().tables:
                rows += t.extract()
    return rows


def from_table(a):
    """{number: (data sheet label, pin type)}. A cell the table finder broke in two ('M1 0') is one value; two cells it
    merged ('85 118' then an empty cell) are two."""
    out = {}
    for r in table_rows(a):
        c = [clean(x) for x in r]
        if len(c) <= max(a.name, a.type):
            continue
        nums = c[: a.cols]
        flat = list(nums)
        for i, x in enumerate(nums):
            if re.fullmatch(r"[0-9A-Z]+ [0-9A-Z]+", x):
                if i + 1 < len(nums) and nums[i + 1] == "":
                    flat[i], flat[i + 1] = x.split(" ")
                else:
                    flat[i] = x.replace(" ", "")
        n = flat[a.col]
        if not re.fullmatch(r"\d+", n):
            continue
        k = int(n)
        if k in out and out[k][0] != c[a.name]:
            sys.exit(f"pad {k}: {out[k][0]!r} and {c[a.name]!r}")
        out[k] = (c[a.name], c[a.type])
    return out


def from_figure(a):
    """{number: (label, '')} from an LQFP drawing: pins 1..n/4 down the left, then along the bottom, up the right and
    back along the top; a label is the nearest text level with its number, on the outside."""
    import pymupdf

    p = pymupdf.open(a.pdf)[a.page - 1]
    lines = []
    for b in p.get_text("dict")["blocks"]:
        for ln in b.get("lines", []):
            t = "".join(s["text"] for s in ln["spans"]).strip()
            x0, y0, x1, y1 = ln["bbox"]
            if t and a.ymin < y0 < a.ymax:
                lines.append((t, (x0 + x1) / 2, (y0 + y1) / 2))
    nums = {int(t): (x, y) for t, x, y in lines if re.fullmatch(r"\d+", t) and 1 <= int(t) <= a.pads}
    labels = [(t, x, y) for t, x, y in lines if not re.fullmatch(r"\d+", t)]
    q = a.pads // 4
    out = {}
    for n, (nx, ny) in nums.items():
        side = "LBRT"[(n - 1) // q]
        if side in "LR":
            c = [(abs(x - nx), t) for t, x, y in labels if abs(y - ny) < 3.5 and ((x < nx) if side == "L" else (x > nx))]
        else:
            c = [(abs(y - ny), t) for t, x, y in labels if abs(x - nx) < 3.5 and ((y > ny) if side == "B" else (y < ny))]
        if c:
            out[n] = (min(c)[1], "")
    return out


def name_of(label):
    """The name dory uses: the GPIO (`PA13`, `PC14`, `PA0` for NXP's `PA[0]`), else the supply or signal (`VCAP_1`)"""
    m = re.search(r"\((P[A-Z]\d+)\)", label)
    if m:
        return m.group(1)
    m = re.fullmatch(r"(P[A-Z])\[(\d+)\]", label)
    if m:
        return m.group(1) + m.group(2)
    m = re.match(r"(P[A-Z]\d+)\b", label)
    if m:
        return m.group(1)
    s = label
    if re.match(r"V [A-Z]", s):
        s = "V" + s[2:]
    s = re.sub(r"[ _]+", "_", s).strip("_")
    return s


def kind(name, ptype):
    if re.fullmatch(r"P[A-Z]\d+", name):
        return "io"
    if name.startswith("VSS"):
        return "ground"
    if name.startswith("V"):
        return "supply"
    if name in ("NRST", "RESET"):
        return "reset"
    if name.startswith("BOOT"):
        return "boot"
    if name in ("XTAL", "EXTAL"):
        return "crystal"
    if name == "PDR_ON":
        return "strap"
    if name.startswith("NC"):
        return "nc"
    return "other"


def main():
    # pymupdf prints an advert for pymupdf_layout on stdout, which would end up in the file
    sys.stdout, real = sys.stderr, sys.stdout
    try:
        run(real)
    finally:
        sys.stdout = real


def run(stdout):
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("mode", choices=["table", "figure"])
    ap.add_argument("--pdf")
    ap.add_argument("--pkl")
    ap.add_argument("--pages", help="table: first-last (1-based)")
    ap.add_argument("--page", type=int, help="figure: the page (1-based)")
    ap.add_argument("--ymin", type=float, default=100)
    ap.add_argument("--ymax", type=float, default=525)
    ap.add_argument("--cols", type=int)
    ap.add_argument("--col", type=int)
    ap.add_argument("--name", type=int)
    ap.add_argument("--type", type=int)
    ap.add_argument("--pads", type=int, required=True)
    ap.add_argument("--part", required=True)
    ap.add_argument("--package", required=True)
    ap.add_argument("--outline", default="lqfp")
    ap.add_argument("--body", type=float, required=True, help="body, mm")
    ap.add_argument("--pitch", type=float, required=True, help="mm")
    ap.add_argument("--cite", required=True)
    ap.add_argument("--checked", default="not run")
    a = ap.parse_args()
    got = from_table(a) if a.mode == "table" else from_figure(a)
    missing = [n for n in range(1, a.pads + 1) if n not in got]
    if missing:
        sys.exit(f"no pad {missing}")
    out = ["# A package for dory's package view (dulse-design docs/152 W8), from scripts/package_from_ds.py.", "", "format = 1", "", "[package]"]
    out.append(f'name = "{a.package}"')
    out.append(f'part = "{a.part}"')
    out.append(f'outline = "{a.outline}"')
    out.append(f"pads = {a.pads}")
    out.append(f"body_mm = {a.body}")
    out.append(f"pitch_mm = {a.pitch}")
    out.append("cite = %s" % json.dumps(a.cite, ensure_ascii=False))
    out.append("checked = %s" % json.dumps(a.checked, ensure_ascii=False))
    out.append("pad = [")
    for n in range(1, a.pads + 1):
        label, ptype = got[n]
        nm = name_of(label)
        # the data sheet's words, tidied where its PDF split a subscript ('V CAP 1 _' is VCAP_1)
        label = re.sub(r"^V ([A-Z])", r"V\1", label).replace(" _", "_").replace("_ ", "_").rstrip("_")
        if re.sub(r"[ _]", "", label) == re.sub(r"[ _]", "", nm):
            label = nm
        out.append('    { n = "%d", name = "%s", label = %s, kind = "%s" },' % (n, nm, json.dumps(label, ensure_ascii=False), kind(nm, ptype)))
    out.append("]")
    stdout.buffer.write(("\n".join(out) + "\n").encode("utf-8"))


if __name__ == "__main__":
    main()
