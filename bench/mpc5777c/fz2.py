#!/usr/bin/env python3
"""freeze.md FZ2: PIT, STM and SWT_A with FRZ 1/0, Core1 in reset or running, halting Core0 or Core1.
Usage: fz2.py DORY OUTDIR TAG HALT (HALT: 0 = `halt`, 1 = `halt --cpu 1`)"""
import json, subprocess, sys, time, os
D, O, TAG, HC = sys.argv[1], sys.argv[2], sys.argv[3], sys.argv[4]
P = ["--probe", "1C3EB85637B5D9F5", "--tap-enable", "GP8", "--khz", "6000"] + os.environ.get("FZ_EXTRA", "").split()
CPU = [] if HC == "0" else ["--cpu", "1"]
os.makedirs(O, exist_ok=True)
log = open(f"{O}/fz2-{TAG}.jsonl", "a")

def dory(*a):
    r = subprocess.run([D, *a, *P, "--json"], capture_output=True, text=True, timeout=120)
    try:
        j = json.loads(r.stdout)
    except Exception:
        j = {"ok": False, "raw": r.stdout[-300:], "err": r.stderr[-300:]}
    log.write(json.dumps({"cmd": a, "rc": r.returncode, "out": j}) + "\n"); log.flush()
    if r.returncode != 0:
        raise SystemExit(f"{a}: rc {r.returncode} {r.stderr[-300:]}")
    return j

def rd(a):
    t = time.time(); w = int(dory("e200", "nexus", "read", hex(a), "4")["result"]["words"][0], 16)
    return w, (t + time.time()) / 2
def wr(a, v): dory("e200", "nexus", "write", hex(a), hex(v))

PIT, STM, SWTA = 0xC3FF0000, 0xFFF3C000, 0xFFF38000
def counted(name, frz, addr, w, s, setup, off):
    setup(frz); time.sleep(0.2)
    a = rd(addr); time.sleep(0.3); b = rd(addr)
    dory("e200", "halt", *CPU)
    c = rd(addr); time.sleep(1.0); e = rd(addr)
    dory("e200", "go", *CPU)
    off()
    return a, b, c, e
def rate(x, y, w, s):
    d = ((y[0] - x[0]) * s) % (1 << w); return d / (y[1] - x[1]), d
def swt_window(frz, secs):
    # CO only reads while WEN is 0: on (TO all ones), wait, off, CO; ticks = 0xFFFF_FFFF - CO
    wr(SWTA, 0xFF00004A); wr(SWTA + 0x08, 0xFFFFFFFF)
    t0 = time.time(); wr(SWTA, 0xFF00004B if frz else 0xFF000049); t0 = (t0 + time.time()) / 2
    time.sleep(secs)
    t1 = time.time(); wr(SWTA, 0xFF00004A); t1 = (t1 + time.time()) / 2
    co = int(dory("e200", "nexus", "read", hex(SWTA + 0x14), "4")["result"]["words"][0], 16)
    d = 0xFFFFFFFF - co
    return d / (t1 - t0), d

out = open(f"{O}/fz2-score.txt", "a")
def say(name, frz, run, dr, hlt, dh):
    ratio = hlt / run if run else float("nan")
    line = f"{TAG:10s} halt{'' if HC == '0' else ' --cpu 1'} {name:10s} FRZ {frz}  running {run:10.0f}/s ({dr})  halted {hlt:10.0f}/s ({dh})  ratio {ratio:.3f}"
    print(line); out.write(line + "\n"); out.flush()

def pit(frz): wr(PIT + 0x108, 0); wr(PIT, 1 if frz else 0); wr(PIT + 0x100, 0xFFFFFFFF); wr(PIT + 0x108, 1)
def pit_off(): wr(PIT + 0x108, 0)
def stm(frz): wr(STM, 0); wr(STM + 4, 0); wr(STM, 1 | (2 if frz else 0))
def stm_off(): wr(STM, 0)
for frz in (1, 0):
    for name, setup, off, addr, w, s in (("PIT CVAL0", pit, pit_off, PIT + 0x104, 32, -1), ("STM CNT", stm, stm_off, STM + 4, 32, 1)):
        a, b, c, e = counted(name, frz, addr, w, s, setup, off)
        say(name, frz, *rate(a, b, w, s), *rate(c, e, w, s))
    r = swt_window(frz, 0.5)
    dory("e200", "halt", *CPU)
    h = swt_window(frz, 1.0)
    dory("e200", "go", *CPU)
    say("SWT_A CO", frz, *r, *h)
