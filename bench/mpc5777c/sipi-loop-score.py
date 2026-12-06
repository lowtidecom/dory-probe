"""Score a sipi-loop.sh run against sipi-loop.md. Usage: python3 sipi-loop-score.py OUTDIR"""
import json
import sys
from pathlib import Path

o = Path(sys.argv[1])
ID = 0x1837701D
RAR, ACKR, CB, TID = 0x80, 0x08, 0x04, 0x70
TOE3 = 0x04000000
out = []


def res(name):
    # a name can repeat (run 2's T3 named both its CDR3 preset write and the read `t3-cdr3`): the later step is the
    # read. The first match was the preset's readback, which made run 2's T3 look lost (sipi-loop.md, run 14)
    return json.loads(sorted(o.glob(f"*-{name}.json"))[-1].read_text())


def w(name):
    r = res(name)
    if not r.get("ok"):
        raise RuntimeError(f"{name}: {r.get('error', {}).get('message')}")
    return int(r["result"]["words"][0], 16)


def check(n, ok, detail):
    out.append((n, "PASS" if ok else "FAIL", detail))


def reading(n, detail):
    out.append((n, "-", detail))


def guard(n, f, *a):
    try:
        f(*a)
    except Exception as e:
        out.append((n, "FAIL", f"{a[0] if a else ''}: no data ({type(e).__name__} {e})"))


reading("bases", (o / "bases.txt").read_text().strip())


def boot(b):
    reading("setup", f"{b}: SIU_HLT2 {w(b + '-hlt2'):#010x}, LFCLKCFG {w(b + '-lfclk'):#x}, LFAST MCR {w(b + '-lmcr'):#010x} GSR {w(b + '-gsr0'):#010x}, SIPI MCR {w(b + '-smcr0'):#010x} -> {w(b + '-smcr'):#010x}")
    c = w(b + "-c1-csr3"), w(b + "-c1-cdr3"), w(b + "-c1-err")
    check("C1", not c[0] & RAR and c[1] != ID and c[2] & TOE3, f"{b} loopback off: CSR3 {c[0]:#x}, CDR3 {c[1]:#010x}, ERR {c[2]:#010x}, SR {w(b + '-c1-ssr'):#x}, GSR {w(b + '-c1-gsr'):#010x}; ERR after w1 {w(b + '-c1-err2'):#010x}")
    s, d, e = w(b + "-t1-csr3"), w(b + "-t1-cdr3"), w(b + "-t1-err")
    check("T1", s & RAR and d == ID and not e & TOE3, f"{b} ID request: CSR3 {s:#x}, CDR3 {d:#010x}, ERR {e:#010x}, GSR {w(b + '-t1-gsr'):#010x}, DFSR {w(b + '-t1-dfsr'):#010x}")
    a = w(b + "-t1-csr3w")
    reading("T1 w1c", f"{b}: CSR3 {s:#x} -> {a:#x} after writing 0x80 (RAR {'cleared' if s & RAR and not a & RAR else 'kept' if a & RAR else 'was never set'})")
    s, e, x = w(b + "-t2-csr3"), w(b + "-t2-err"), w(b + "-t2-x")
    check("T2", s & ACKR and x == 0xC0DE0003, f"{b} write request: CSR3 {s:#x}, ERR {e:#010x}, word {x:#010x}")
    a = w(b + "-t2-csr3w")
    reading("T2 w1c", f"{b}: CSR3 {s:#x} -> {a:#x} after writing 0x08 (ACKR {'cleared' if s & ACKR and not a & ACKR else 'kept' if a & ACKR else 'was never set'})")
    s, d, e = w(b + "-t3-csr3"), w(b + "-t3-cdr3"), w(b + "-t3-err")
    check("T3", s & RAR and d == 0xC0DE0003, f"{b} read request: CSR3 {s:#x}, CDR3 {d:#010x}, ERR {e:#010x}")
    a = w(b + "-t3-csr3w")
    reading("T3 w1c", f"{b}: CSR3 {s:#x} -> {a:#x} after writing 0x88")
    k, kd, ka = w(b + "-k-csr0"), w(b + "-k-cdr0"), w(b + "-k-csr0w")
    k2, kx, k2a = w(b + "-k2-csr0"), w(b + "-k2-x"), w(b + "-k2-csr0w")
    check("K", k & RAR and kd == ID and not ka & RAR and k2 & ACKR and kx == 0xC0DE0000 and not k2a & ACKR,
          f"{b} channel 0: ID CSR0 {k:#x} CDR0 {kd:#010x} -> {ka:#x} after 0x80; write CSR0 {k2:#x} word {kx:#010x} -> {k2a:#x} after 0x08")
    reading("TID", f"{b}: CSR3 TID {(w(b + '-t1-csr3') & TID) >> 4} {(w(b + '-t2-csr3') & TID) >> 4} {(w(b + '-t3-csr3') & TID) >> 4}, CSR0 {(k & TID) >> 4} {(k2 & TID) >> 4}; ERR at end {w(b + '-end-err'):#010x}")
    return a


for b in ["B1", "B2", "B3"]:
    guard("boot", boot, b)


# the answer to m77-sipi-1: does writing 1 clear CSR3's RAR and ACKR, the same way in all three boots?
def verdict():
    rows = []
    for b in ["B1", "B2", "B3"]:
        rows.append(((w(b + "-t1-csr3") & RAR, w(b + "-t1-csr3w") & RAR), (w(b + "-t2-csr3") & ACKR, w(b + "-t2-csr3w") & ACKR)))
    set_all = all(r[0][0] and r[1][0] for r in rows)
    clr = {(r[0][1] == 0, r[1][1] == 0) for r in rows}
    check("m77-sipi-1", set_all and len(clr) == 1, f"both bits set in all boots: {set_all}; (RAR cleared, ACKR cleared) by writing 1: {sorted(clr)}")


guard("verdict", verdict)
guard("stock", lambda: reading("stock", f"after reset: {res('stock-status')['result'].get('osr')}"))

for n, s, d in out:
    print(f"{n:12} {s:5} {d}")
print(f"{sum(1 for x in out if x[1] == 'PASS')} pass, {sum(1 for x in out if x[1] == 'FAIL')} fail")
