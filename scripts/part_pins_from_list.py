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


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("list", help="the pin list JSON")
    ap.add_argument("--roles", nargs="*", default=[], help="PIN=role[,role..]")
    ap.add_argument("--no-pull", nargs="*", default=[], help="pins whose weak pulls don't take")
    ap.add_argument("--port-pcr", action="store_true", help="BSDL port PAD_n with n = port * 16 + bit (an MPC56xx SIUL)")
    ap.add_argument("--leave-out", nargs="*", default=[], help="pins the package doesn't have as GPIO")
    ap.add_argument("--cite", default="", help="the [pins] cite, or @FILE to read it from a UTF-8 file")
    ap.add_argument("--checked", default="not run")
    a = ap.parse_args()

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
