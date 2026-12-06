"""Score a nexus-cache.sh run against nexus-cache.md. Usage: python3 nexus-cache-score.py OUTDIR"""
import json
import sys
from pathlib import Path

o = Path(sys.argv[1])
STALE = 0xC0C0C0C0
out = []


def res(name):
    return json.loads(next(o.glob(f"*-{name}.json")).read_text())


def check(n, ok, detail):
    out.append((n, "PASS" if ok else "FAIL", detail))


def reading(n, detail):
    out.append((n, "-", detail))


def guard(n, f, *a):
    try:
        f(*a)
    except Exception as e:
        out.append((n, "FAIL", f"{a[0] if a else ''}: no data ({type(e).__name__} {e})"))


def word(name):
    r = res(name)
    if not r.get("ok"):
        return None, (r.get("error") or {}).get("message")
    return int(r["result"]["words"][0], 16), None


def fu(name):
    w = [int(x, 16) for x in res(name)["result"]["words"]]
    return w[0], w[0x40 // 4]


def _blk(b):
    c0, _ = word(f"{b}-c0")
    c1, _ = word(f"{b}-c1")
    f0, u0 = fu(f"{b}-fu0")
    f1, u1 = fu(f"{b}-fu1")
    check("V1", c0 == c1 == STALE and u1 > u0, f"{b}: C over Nexus {c0:#010x} / {c1:#010x}; U {u0} -> {u1} (+{u1 - u0})")
    check("V2", f1 > f0 and abs((f1 - f0) - (u1 - u0)) <= 0.1 * (u1 - u0), f"{b}: F {f0} -> {f1} (+{f1 - f0}) against U +{u1 - u0}")
    r3 = res(f"{b}-regs")["result"]["regs"]["gpr"][3]
    v = {k: word(f"{b}-{k}") for k in ("bypass", "cached", "mmu", "nexus")}
    show = ", ".join(f"{k} {x:#x}" if x is not None else f"{k} ERROR {e}" for k, (x, e) in v.items())
    core = all(v[k][0] is not None and abs(v[k][0] - r3) <= 1 for k in ("bypass", "cached", "mmu"))
    check("V3", core and v["nexus"][0] == STALE, f"{b}: r3 {r3:#x}; {show}")
    u, e = word(f"{b}-u")
    reading("V3 U", f"{b}: U by bypass {u if u is None else hex(u)} {e or ''} (r3 {r3:#x})")
    c2, _ = word(f"{b}-c2")
    _, u2 = fu(f"{b}-fu2")
    _, u3 = fu(f"{b}-fu3")
    check("V4", c2 == STALE and u3 > u2, f"{b}: C over Nexus after go {c2:#010x}; U {u2} -> {u3}")
    reading("rate", f"{b}: U +{u1 - u0} between the two running reads (about 1 s)")


for b in ["K1", "K2", "K3"]:
    guard("block", _blk, b)
guard("stock", lambda: reading("stock", f"after reset: {res('stock-status')['result'].get('osr')}, FIFO {sorted(set(res('stock-pcfifo')['result']['targets']))}"))
for n, s, d in out:
    print(f"{n:8} {s:5} {d}")
print(f"{sum(1 for x in out if x[1] == 'PASS')} pass, {sum(1 for x in out if x[1] == 'FAIL')} fail")
