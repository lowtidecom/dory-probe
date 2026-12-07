#!/usr/bin/env python3
"""freeze.md FZ1: which timers keep counting while Core0 is halted. Usage: fz1.py DORY OUTDIR BOOT"""
import json, subprocess, sys, time, os
D, O, BOOT = sys.argv[1], sys.argv[2], sys.argv[3]
P = ["--probe", "1C3EB85637B5D9F5", "--tap-enable", "GP8", "--khz", "6000"]
os.makedirs(O, exist_ok=True)
log = open(f"{O}/fz1-b{BOOT}.jsonl", "a")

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

def wr(a, v):
    dory("e200", "nexus", "write", hex(a), hex(v))

# each timer: (name, setup(frz), counter address, width bits, sign (+1 counts up), off)
PIT, STM, SWTA, EMIOS, ETPU = 0xC3FF0000, 0xFFF3C000, 0xFFF38000, 0xFFE64000, 0xC3FC0000
def pit(frz):
    wr(PIT + 0x108, 0); wr(PIT + 0x0, 1 if frz else 0); wr(PIT + 0x100, 0xFFFFFFFF); wr(PIT + 0x108, 1)
def pit_off(): wr(PIT + 0x108, 0)
def stm(frz):
    wr(STM, 0); wr(STM + 4, 0); wr(STM, 1 | (2 if frz else 0))
def stm_off(): wr(STM, 0)
def swta(frz):
    wr(SWTA, 0xFF00004A); wr(SWTA + 0x08, 0xFFFFFFFF); wr(SWTA, 0xFF00004B if frz else 0xFF000049)
def swta_off(): wr(SWTA, 0xFF00004A)
def emios(frz):
    # MCR: GPREN, GPRE 255, FRZ if asked (MDIS 0); channel 0: A0 0xFFFFFF, C0 = MC up internal clock (MODE 0x10),
    # BSL 3 (internal counter), UCPRE /4, UCPREN, FREN if asked
    wr(EMIOS, 0x04000000 | 0xFF00 | (0x20000000 if frz else 0))
    wr(EMIOS + 0x2C, 0); wr(EMIOS + 0x20, 0xFFFFFF)
    wr(EMIOS + 0x2C, 0x10 | 0x600 | 0x0C000000 | 0x02000000 | (0x80000000 if frz else 0))
def emios_off(): wr(EMIOS + 0x2C, 0); wr(EMIOS, 0)
def etpu(frz):
    # no FRZ bit on the eTPU: both variants the same set-up. TBCR_ENG1 TCR1CTL 2, TCR1P 255; MCR GTBE
    wr(ETPU + 0x20, (2 << 14) | 0xFF); wr(ETPU + 0x0, 1)
def etpu_off(): wr(ETPU + 0x0, 0)
T = [("PIT CVAL0", pit, pit_off, PIT + 0x104, 32, -1), ("STM CNT", stm, stm_off, STM + 4, 32, 1),
     ("SWT_A CO", swta, swta_off, SWTA + 0x14, 32, -1), ("eMIOS_0 CNT0", emios, emios_off, EMIOS + 0x28, 24, 1),
     ("eTPU_A TCR1", etpu, etpu_off, ETPU + 0x24, 24, 1)]

def rate(a, b, w, s):
    (v0, t0), (v1, t1) = a, b
    d = ((v1 - v0) * s) % (1 << w)
    return d / (t1 - t0), d

out = open(f"{O}/fz1-score.txt", "a")
for name, setup, off, addr, w, s in T:
    for frz in (1, 0):
        dory("e200", "go") if dory("e200", "status")["result"].get("halted") else None
        setup(frz)
        time.sleep(0.2)
        a = rd(addr); time.sleep(0.3); b = rd(addr)
        dory("e200", "halt")
        c = rd(addr); time.sleep(1.0); e = rd(addr)
        dory("e200", "go")
        f = rd(addr)
        off()
        run, dr = rate(a, b, w, s)
        hlt, dh = rate(c, e, w, s)
        ratio = hlt / run if run else float("nan")
        line = f"b{BOOT} {name:14s} FRZ {frz}  running {run:12.0f}/s ({dr})  halted {hlt:12.0f}/s ({dh})  ratio {ratio:.3f}  after go {f[0]:#010x}"
        print(line); out.write(line + "\n"); out.flush()
