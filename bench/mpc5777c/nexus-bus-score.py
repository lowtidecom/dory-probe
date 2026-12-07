"""Score a nexus-bus.sh run against nexus-bus.md. Usage: python3 nexus-bus-score.py OUTDIR"""
import json
import sys
from pathlib import Path

o = Path(sys.argv[1])
out = []


def res(name):
    return json.loads(next(o.glob(f"*-{name}.json")).read_text())


def times():
    t = {}
    for line in (o / "times.txt").read_text().splitlines():
        p = line.split()
        t[p[1]] = (float(p[3].split("=")[1]), float(p[4].split("=")[1]))
    return t


T = times()


def check(n, ok, detail):
    out.append((n, "PASS" if ok else "FAIL", detail))


def reading(n, detail):
    out.append((n, "-", detail))


def guard(n, f, *a):
    try:
        f(*a)
    except Exception as e:
        out.append((n, "FAIL", f"{a[0] if a else ''}: no data ({type(e).__name__} {e})"))


def mem(name):
    """(DST[0], COUNT) from the 0x108-byte read at DST"""
    w = [int(x, 16) for x in res(name)["result"]["words"]]
    return w[0], w[0x100 // 4]


def watch(name):
    r = res(name)
    rr = r.get("result") or {}
    moved = {}
    if rr.get("at_end") and rr.get("expected"):
        moved = {k: (rr["expected"][k], v) for k, v in rr["at_end"].items() if v != rr["expected"][k]}
    return rr.get("hit"), moved, rr, (r.get("error") or {}).get("message")


def _blk(b):
    d0, c0 = mem(f"{b}-m0")
    d1, c1 = mem(f"{b}-m1")
    es = [int(x, 16) for x in res(f"{b}-es")["result"]["words"]]
    check("B0", c1 - c0 >= 10_000 and 0 <= c0 - d0 <= 2 and 0 <= c1 - d1 <= 2 and es[1] == 0, f"{b}: COUNT {c0} -> {c1} (+{c1 - c0}), DST[0] {d0} / {d1}; eDMA_A CR {es[0]:#010x} ES {es[1]:#010x}")
    hit, moved, rr, e = watch(f"{b}-b1")
    check("B1", bool(hit), f"{b} write at DST: hit {hit} in {rr.get('changed_s')} s, moved {moved} {e or ''}")
    dc1 = moved.get("DC1")
    reading("B1 DC1", f"{b}: DC1 moved {dc1} (predicted TM 0b010)" if dc1 else f"{b}: DC1 didn't move")
    for c in ("c-other", "c-read", "c-count", "c-b", "c-sipi"):
        h, m, r2, e2 = watch(f"{b}-{c}")
        check(f"B1 control", h is False and not m, f"{b} {c}: hit {h}, moved {m} ({r2.get('client')}, IR {r2.get('ir_capture')}) {e2 or ''}")
    hit, moved, rr, e = watch(f"{b}-b2")
    check("B2", bool(hit), f"{b} read at SRC: hit {hit} in {rr.get('changed_s')} s, moved {moved} {e or ''}")
    h, m, r2, e2 = watch(f"{b}-c-halted")
    check("B2 control", h is False and not m, f"{b} core halted, read at SRC: hit {h}, moved {m} {e2 or ''}")
    _, c2 = mem(f"{b}-m2")
    _, c3 = mem(f"{b}-m3")
    check("B3", c3 - c2 >= 10_000, f"{b}: COUNT {c2} -> {c3} after the watches")
    for c in ("b1", "c-b", "c-sipi"):
        _, _, r3, _ = watch(f"{b}-{c}")
        reading("before", f"{b} {r3.get('client')}: IR {r3.get('ir_capture')}, {r3.get('before')}")


for b in ["K1", "K2", "K3"]:
    guard("block", _blk, b)


def _stock():
    h, m, r, e = watch("stock-watch")
    reading("stock", f"any access at 0x400011B4, stock image: hit {h} in {r.get('changed_s')} s, moved {m} {e or ''}; FIFO {sorted(set(res('stock-pcfifo')['result']['targets']))}")


guard("stock", _stock)
for n, s, d in out:
    print(f"{n:12} {s:5} {d}")
print(f"{sum(1 for x in out if x[1] == 'PASS')} pass, {sum(1 for x in out if x[1] == 'FAIL')} fail")
