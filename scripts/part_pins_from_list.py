#!/usr/bin/env python3
"""The [pins] section of a part file (dulse-design docs/147 Q3, pad by pad) from a pin list JSON, the form
`dulsec debug pins` writes and `dory pins --list` used to read.

Only the part's half is kept: each pin's input register and bit, its four field-write lists, the setup writes and
the register order. The board's half of the list (skip, never_drive, expect, net, label) belongs in a board file
(docs/147 §147.7) and is left out here. Roles, BSDL port names and no_pull come from the options.

Until `dulsec gen dory-part` exists this is how the STM32F42x file's pins were made:

    dulsec debug pins examples/nucleo_f429zi_eth --out f429-list.json
    python scripts/part_pins_from_list.py f429-list.json --roles PA13=swdio,tms PA14=swclk,tck ... > pins.toml

Then paste the output over the file's [pins] section and set its cite and checked lines.

Each pin also gets `float` (an input with no pull: docs/152 W8) by a family's rule, `--float stm32` or `--float
siul`. A part file made before that has its `float` lines added in place by `--add-float PART.toml --float RULE`.
"""

import argparse
import json
import sys


def num(s):
    return int(s, 0) if isinstance(s, str) else int(s)


def op(o):
    return "{ addr = 0x%08X, mask = 0x%08X, value = 0x%08X }" % (num(o["addr"]), num(o["mask"]), num(o["value"]))


def ops(v):
    return "[" + ", ".join(op(o) for o in v) + "]"


def float_ops(rule, up, down):
    """An input with no pull, from the pin's pull_up and pull_down writes.
    stm32: GPIOx_PUPDR's field is 01 for up and 10 for down, 00 for none (RM0090 §8.4.4): each write's value is the two
    lists' values ANDed, which leaves MODER's input (00) and clears PUPDR.
    siul: an MPC56xx PCR, IBE with WPE (and WPS for up) for a pull (MPC5606BK RM Rev. 2 §20.5.3.8): WPE and WPS
    (0x0002, 0x0001 of each 16-bit half) cleared from the pull_up write, IBE left."""
    out = []
    for o in up:
        o = dict(o)
        if rule == "stm32":
            d = [x for x in down if num(x["addr"]) == num(o["addr"]) and num(x["mask"]) == num(o["mask"])]
            if d:
                o["value"] = num(o["value"]) & num(d[0]["value"])
        elif rule == "siul":
            o["value"] = num(o["value"]) & ~0x00030003 & 0xFFFFFFFF
        else:
            raise SystemExit("--float: stm32 or siul")
        out.append(o)
    return out


def parse_ops(text):
    import re
    return [{"addr": a, "mask": m, "value": v} for a, m, v in re.findall(r"addr = (0x[0-9A-Fa-f]+), mask = (0x[0-9A-Fa-f]+), value = (0x[0-9A-Fa-f]+)", text)]


def add_float(path, rule):
    """`float = [..]` after each pin's pull_down line, from its pull_up and pull_down (a line already there is
    replaced). Every other line is kept as it is."""
    lines = open(path, encoding="utf-8").read().split(chr(10))
    out, up = [], None
    for ln in lines:
        if ln.startswith("float = "):
            continue
        out.append(ln)
        if ln.startswith("pull_up = "):
            up = parse_ops(ln)
        elif ln.startswith("pull_down = "):
            out.append("float = " + ops(float_ops(rule, up, parse_ops(ln))))
    open(path, "w", encoding="utf-8", newline=chr(10)).write(chr(10).join(out))


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("list", nargs="?", help="the pin list JSON")
    ap.add_argument("--roles", nargs="*", default=[], help="PIN=role[,role..]")
    ap.add_argument("--no-pull", nargs="*", default=[], help="pins whose weak pulls don't take")
    ap.add_argument("--port-pcr", action="store_true", help="BSDL port PAD_n with n = port * 16 + bit (an MPC56xx SIUL)")
    ap.add_argument("--leave-out", nargs="*", default=[], help="pins the package doesn't have as GPIO")
    ap.add_argument("--cite", default="", help="the [pins] cite, or @FILE to read it from a UTF-8 file")
    ap.add_argument("--checked", default="not run")
    ap.add_argument("--float", choices=["stm32", "siul"], help="each pin's float writes by this family's rule")
    ap.add_argument("--add-float", metavar="PART.toml", help="add the float lines to this part file in place, then stop")
    a = ap.parse_args()
    if a.add_float:
        add_float(a.add_float, a.float)
        return

    lst = json.load(open(a.list, encoding="utf-8"))
    if a.cite.startswith("@"):
        a.cite = open(a.cite[1:], encoding="utf-8").read().strip()
    roles = {}
    for r in a.roles:
        p, v = r.split("=")
        roles[p.upper()] = v.split(",")
    out = ["[pins]"]
    out.append("cite = %s" % json.dumps(a.cite or lst.get("source", ""), ensure_ascii=False))
    out.append("checked = %s" % json.dumps(a.checked, ensure_ascii=False))
    out.append("setup = " + ops(lst.get("setup", [])))
    regs = [num(x) for x in lst["registers"]]
    out.append("registers = [")
    for k in range(0, len(regs), 6):
        out.append("    " + ", ".join("0x%08X" % r for r in regs[k : k + 6]) + ",")
    out.append("]")
    leave = {p.upper() for p in a.leave_out}
    nopull = {p.upper() for p in a.no_pull}
    for p in lst["pins"]:
        n = p["name"]
        if n.upper() in leave:
            continue
        out.append("")
        out.append("[[pins.pin]]")
        out.append('name = "%s"' % n)
        out.append("read = 0x%08X" % num(p["read"]))
        out.append("bit = %d" % p["bit"])
        for w in ("pull_up", "pull_down", "drive_high", "drive_low"):
            out.append("%s = %s" % (w, ops(p["ops"][w])))
            if w == "pull_down" and a.float:
                out.append("float = " + ops(float_ops(a.float, p["ops"]["pull_up"], p["ops"]["pull_down"])))
        if n.upper() in roles:
            out.append("roles = [%s]" % ", ".join('"%s"' % r for r in roles[n.upper()]))
        if a.port_pcr:
            pcr = (ord(n[1].upper()) - ord("A")) * 16 + int(n[2:])
            out.append('port = "PAD_%d"' % pcr)
        if n.upper() in nopull:
            out.append("no_pull = true")
    sys.stdout.buffer.write(("\n".join(out) + "\n").encode("utf-8"))


if __name__ == "__main__":
    main()
