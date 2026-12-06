"""Score a nexus-reset.sh run against nexus-reset.md. Usage: python3 nexus-reset-score.py OUTDIR"""
import json
import sys
from pathlib import Path

o = Path(sys.argv[1])
IDLE = 0x0081AB2E
out = []


def res(name):
    return json.loads(next(o.glob(f"*-{name}.json")).read_text())


def check(n, ok, detail):
    out.append((n, "PASS" if ok else "FAIL", detail))


def guard(n, f, *a):
    try:
        f(*a)
    except Exception as e:
        out.append((n, "FAIL", f"{a[0] if a else ''}: no data ({type(e).__name__} {e})"))


def breaks(name):
    return [(k, int(a.split()[0], 16)) for k, a in res(name)["result"]["points"]["breaks"]]


def waited(name):
    r = res(name)
    if r.get("ok") and "halted" in r["result"]:
        h = r["result"]["halted"]
        return int(h["pc"], 16) if isinstance(h["pc"], str) else h["pc"], h.get("why")
    return None, (r.get("error") or {}).get("message")


def pc(name):
    return int(res(name)["result"]["cpuscr"]["pc"], 16)


def _r0():
    p, why = waited("R0-wait")
    check("R0", p == IDLE, f"breaks {breaks('R0-breaks')}; wait: pc {p and hex(p)} {why}")


guard("R0", _r0)


def _r1(b):
    b1, b2 = breaks(f"{b}-b1"), breaks(f"{b}-b2")
    p, why = waited(f"{b}-wait")
    check("R1", any(a == IDLE for _, a in b2) and p == IDLE, f"{b}: before the reset {b1}, after {b2}; wait: pc {p and hex(p)} {why}")
    cp, cwhy = waited(f"{b}-cwait")
    check("R1 control", cp is None and not breaks(f"{b}-cb"), f"{b}: after clear + reset {breaks(f'{b}-cb')}; wait: {cp and hex(cp)} {cwhy}")


for b in ["R1a", "R1b", "R1c"]:
    guard("R1", _r1, b)


def _r2(b):
    w = [int(x, 16) for x in res("rchw")["result"]["words"]]
    entry = w[1]
    r = res(f"{b}-entry")["result"]
    p = int(r["cpuscr"]["pc"], 16)
    fifo = sorted(set(res(f"{b}-fifo")["result"]["targets"]))
    check("R2", p == entry and (w[0] >> 16) & 0xFF == 0x5A and [int(x, 16) for x in fifo] == [IDLE], f"{b}: RCHW {w[0]:#010x} entry {entry:#010x}; stopped at {p:#010x} (rchw {r.get('rchw')}); FIFO after go {fifo}")
    check("R2 control", pc(f"{b}-plain") == 0xFFFFFFFC, f"{b}: plain reset --halt at {pc(f'{b}-plain'):#010x}")


for b in ["R2a", "R2b", "R2c"]:
    guard("R2", _r2, b)
guard("stock", lambda: out.append(("stock", "-", f"after reset: {res('stock-status')['result'].get('osr')}, FIFO {sorted(set(res('stock-pcfifo')['result']['targets']))}")))

for n, s, d in out:
    print(f"{n:12} {s:5} {d}")
print(f"{sum(1 for x in out if x[1] == 'PASS')} pass, {sum(1 for x in out if x[1] == 'FAIL')} fail")
