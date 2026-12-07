#!/usr/bin/env python3
"""Runs every `$ dory` example in docs/mpc5777c.md on the DEVB and diffs the output against the guide.

Usage: guide-check.py DORY OUTDIR [--plan guide-check.plan] [--files DIR] [--var NAME=PATH ...] [--doc FILE]

The plan says what state each example needs (setup commands the guide doesn't show) and which examples are
skipped and why. `run CMD` takes the guide's next unused example with exactly that command, so a command the
guide shows twice is run twice, in the guide's order. Every example the plan doesn't run or skip is listed as
not covered. Each example comes out as one of:
  same         every line the same (a `...` line in the guide stands for any number of lines)
  values       the same words, different numbers (pcs, counts, times: expected run to run)
  drift        the words differ, or lines are missing or extra: the guide or the tool needs fixing
`(gdb)` blocks aren't run here; gc1.sh and gc2.sh are their checks.
"""
import argparse
import difflib
import os
import re
import shlex
import subprocess
import sys
import time

PROBE = ["--probe", "1C3EB85637B5D9F5", "--tap-enable", "GP8", "--khz", "6000"]
HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(os.path.dirname(HERE))
# lines the tool prints once per JCOMP rise, so whichever example comes first after a release gets it
ONCE = ("(JCOMP is up from here on",)


def examples(doc):
    """[(line, command, [expected lines])] from the doc's fences, `$ dory ` prompts only"""
    out = []
    fence = False
    cur = None
    for n, line in enumerate(open(doc, encoding="utf-8").read().split("\n"), 1):
        if line.startswith("```"):
            fence = not fence
            cur = None
            continue
        if not fence:
            continue
        if line.startswith("$ dory "):
            cur = (n, line[len("$ dory "):].strip(), [])
            out.append(cur)
        elif line.startswith("$ ") or line.startswith("(gdb)"):
            cur = None
        elif cur is not None:
            cur[2].append(line)
    return out


# any token with a digit in it (0x..., 1.23, ch4, f_0081a8c8, MPC5777C) is a value
NUM = re.compile(r"[^\s,()\[\]:=]*\d[^\s,()\[\]:=]*")


def shape(s):
    s = " ".join(NUM.sub("#", s).split())
    # a comma list of like items ("ch# #%, ch# #%, ...") is one item, however long
    out = []
    for x in s.split(", "):
        if not out or out[-1] != x:
            out.append(x)
    return ", ".join(out)


def plain(s):
    return " ".join(s.split())


def is_gap(s):
    return s.strip().startswith("...")


def runs(lines):
    """lines as (shape, plain, count): rows of one shape in a row are one, as a table's length varies run to run"""
    out = []
    for l in lines:
        s = shape(l)
        if out and out[-1][0] == s and not is_gap(l):
            out[-1] = (s, out[-1][1] + [plain(l)], out[-1][2] + 1)
        else:
            out.append((s, [plain(l)], 1))
    return out


def compare(exp, act):
    """'same', 'values' or 'drift', and the lines that say why"""
    while exp and not exp[-1].strip():
        exp = exp[:-1]
    # a `...` between rows of one shape (r0-r3 ... r28-r31) is part of that table, not a gap
    keep = []
    for j, l in enumerate(exp):
        if is_gap(l) and keep and j + 1 < len(exp) and not is_gap(exp[j + 1]) and shape(keep[-1]) == shape(exp[j + 1]):
            continue
        keep.append(l)
    exp = keep
    segs, cur = [], []
    lead_gap = bool(exp) and is_gap(exp[0])
    for l in exp:
        if is_gap(l):
            if cur:
                segs.append(runs(cur))
            cur = []
            segs.append(None)
        else:
            cur.append(l)
    if cur:
        segs.append(runs(cur))
    ra = runs(act)
    p = 0
    anchored = not lead_gap
    exact = True
    why = []
    for s in segs:
        if s is None:
            anchored = False
            continue
        found = None
        starts = [p] if anchored else range(p, len(ra) - len(s) + 1)
        for i in starts:
            if i + len(s) <= len(ra) and all(a[0] == e[0] for a, e in zip(ra[i:i + len(s)], s)):
                found = i
                break
            # the same lines in another order: a table sorted by a count that ties or nearly does
            if i + len(s) <= len(ra) and sorted(a[0] for a in ra[i:i + len(s)]) == sorted(e[0] for e in s):
                found = i
                exact = False
                why.append("(the same lines in another order)")
                break
        if found is None:
            why = list(difflib.unified_diff([shape(x) for x in exp], [shape(x) for x in act], "guide", "board", lineterm="", n=1))
            return "drift", why
        for a, e in zip(ra[found:found + len(s)], s):
            if a[1] != e[1]:
                exact = False
                why += [f"- {x}" for x in e[1]] + [f"+ {x}" for x in a[1]]
        p = found + len(s)
        anchored = True
    if segs and segs[-1] is not None and p != len(ra):
        return "drift", ["extra lines on the board:"] + [f"+ {x}" for r in ra[p:] for x in r[1]]
    return ("same" if exact else "values"), why


def parse_plan(path, var):
    steps = []
    for n, raw in enumerate(open(path, encoding="utf-8"), 1):
        line = raw.strip()
        if not line or line.startswith("#"):
            continue
        for k, v in var.items():
            line = line.replace("${" + k + "}", v)
        kind, _, rest = line.partition(" ")
        if kind not in ("scenario", "setup", "run", "skip", "sleep"):
            sys.exit(f"{path}:{n}: unknown step {kind!r}")
        steps.append((n, kind, rest.strip()))
    return steps


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("dory")
    ap.add_argument("outdir")
    ap.add_argument("--plan", default=os.path.join(HERE, "guide-check.plan"))
    ap.add_argument("--doc", default=os.path.join(REPO, "docs", "mpc5777c.md"))
    ap.add_argument("--files", help="a directory of files the examples name that aren't in the repo")
    ap.add_argument("--var", action="append", default=[], help="NAME=VALUE, for ${NAME} in the plan")
    ap.add_argument("--dry", action="store_true", help="check the plan against the guide, run nothing")
    a = ap.parse_args()
    var = dict(v.split("=", 1) for v in a.var)
    exs = examples(a.doc)
    used = [None] * len(exs)
    steps = parse_plan(a.plan, var)

    # the examples run from a work directory holding bench/mpc5777c's files, the extra files and the repo's
    # bench/ (so `bench/mpc5777c/cov/...` works as the guide writes it)
    os.makedirs(a.outdir, exist_ok=True)
    work = os.path.join(a.outdir, "work")
    os.makedirs(work, exist_ok=True)
    for d in ([] if a.dry else [HERE] + ([a.files] if a.files else [])):
        for f in os.listdir(d):
            t = os.path.join(work, f)
            if not os.path.lexists(t):
                os.symlink(os.path.join(os.path.abspath(d), f), t)
    if not a.dry and not os.path.lexists(os.path.join(work, "bench")):
        os.symlink(os.path.join(REPO, "bench"), os.path.join(work, "bench"))

    def take(cmd, n):
        for i, (line, c, _) in enumerate(exs):
            if used[i] is None and c == cmd:
                return i
        sys.exit(f"plan line {n}: no unused example `{cmd}` in the guide")

    results = []
    k = 0
    scen = ""
    for n, kind, rest in steps:
        if kind == "scenario":
            scen = rest
            continue
        if kind == "skip":
            cmd, _, reason = rest.partition(" -- ")
            i = take(cmd.strip(), n)
            used[i] = ("skip", reason.strip())
            continue
        if kind == "run":
            i = take(rest, n)
            used[i] = ("run", None)
        if a.dry:
            continue
        if kind == "sleep":
            time.sleep(float(rest))
            continue
        k += 1
        args = shlex.split(rest) + PROBE
        t0 = time.time()
        try:
            p = subprocess.run([a.dory] + args, cwd=work, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, timeout=180)
            out, rc = p.stdout, p.returncode
        except subprocess.TimeoutExpired as e:
            out, rc = (e.stdout or b"").decode() if isinstance(e.stdout, bytes) else (e.stdout or ""), "timeout"
        dt = time.time() - t0
        act = [l for l in out.rstrip("\n").split("\n") if not l.startswith(ONCE)] if out.strip() else []
        f = os.path.join(a.outdir, f"{k:03d}-{kind}.txt")
        with open(f, "w", encoding="utf-8") as fh:
            fh.write(f"[{scen}] $ dory {rest}\n{out}(rc {rc}, {dt:.2f} s)\n")
        print(f"[{scen}] {kind} dory {rest}  (rc {rc}, {dt:.2f} s)", flush=True)
        if kind == "run":
            cls, why = compare(exs[i][2], act)
            used[i] = ("run", (cls, why, rc, os.path.basename(f)))
            print(f"    {cls}", flush=True)
            if cls == "drift":
                for w in why[:12]:
                    print("    " + w)

    counts = {}
    lines = ["# guide-check", "", f"doc {os.path.relpath(a.doc, REPO)}, plan {os.path.basename(a.plan)}, {len(exs)} examples", "",
             "| guide line | example | result | file |", "|---|---|---|---|"]
    detail = []
    for (line, cmd, _), u in zip(exs, used):
        if u is None:
            res, fn = "NOT COVERED", ""
        elif u[0] == "skip":
            res, fn = f"skipped: {u[1]}", ""
        elif u[1] is None:
            res, fn = "planned (dry run)", ""
        else:
            cls, why, rc, fn = u[1]
            res = f"{cls} (rc {rc})"
            if cls != "same":
                detail.append(f"### line {line}: `{cmd}` ({cls})\n\n```\n" + "\n".join(why) + "\n```\n")
        key = res.split(" ")[0].rstrip(":")
        counts[key] = counts.get(key, 0) + 1
        lines.append(f"| {line} | `{cmd}` | {res} | {fn} |")
    lines += ["", "counts: " + ", ".join(f"{v} {k}" for k, v in sorted(counts.items())), ""] + detail
    with open(os.path.join(a.outdir, "report.md"), "w", encoding="utf-8") as fh:
        fh.write("\n".join(lines) + "\n")
    print("counts: " + ", ".join(f"{v} {k}" for k, v in sorted(counts.items())))
    bad = counts.get("drift", 0) + counts.get("NOT", 0)
    sys.exit(1 if bad else 0)


if __name__ == "__main__":
    main()
