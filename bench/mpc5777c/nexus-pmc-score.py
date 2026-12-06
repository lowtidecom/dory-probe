"""Score nexus-pmc.sh against nexus-pmc.md. Usage: python3 nexus-pmc-score.py OUTDIR"""
import json
import sys
from pathlib import Path

o = Path(sys.argv[1])
out = []


def res(name):
    return json.loads(next(o.glob(f"*-{name}.json")).read_text())


def counts(name):
    r = res(name)["result"]
    return {c["event"]: c["count"] for c in r["counts"]}, r.get("word", {}).get("delta"), r["seconds"]


def check(n, ok, d):
    out.append((n, "PASS" if ok else "FAIL", d))


for b in ["K1", "K2", "K3"]:
    try:
        c, d, _ = counts(f"{b}-p1")
        check("P1", abs(c["stores"] - d) <= 1 and abs(c["loads"] - d) <= 1 and abs(c["insns"] - 6 * d) <= 12 and abs(c["taken"] - 3 * d) <= 3, f"{b}: {c}, VAR +{d} (6x {6 * d}, 3x {3 * d})")
        c, d, s = counts(f"{b}-p2")
        check("P2", abs(c["branches"] - 3 * d) <= 3 and abs(c["int"] - d) <= 3, f"{b}: {c}, VAR +{d}")
        out.append(("P2 cycles", "-", f"{b}: {c['cycles']} cycles in {s:.3f} s ({c['cycles'] / s / 1e6:.2f} MHz host-timed), {c['cycles'] / c['insns']:.2f} a instruction"))
        c, d, _ = counts(f"{b}-nothing")
        check("P1 control", c["0"] == 0 and d > 0, f"{b}: event 0 counted {c['0']}, VAR +{d}")
        r0, r1 = res(f"{b}-read0")["result"], res(f"{b}-read1")["result"]
        keys = ["pmgc0", "pmc", "pmlca", "pmlcb"]
        check("P3", all(r0[k] == r1[k] for k in keys), f"{b}: before {[r0[k] for k in keys]}, after {[r1[k] for k in keys]}")
    except Exception as e:
        check("block", False, f"{b}: no data ({type(e).__name__} {e})")
try:
    c, _, s = counts("stock-pmc")
    k = res("stock-count")["result"]
    a, b = c["insns"] / s, k["count"] / k["seconds"]
    check("P4", abs(a / b - 1) <= 0.05, f"PMC {a:.0f}/s, DBCNT {b:.0f}/s ({a / b:.4f}); cycles {c['cycles']} ({c['cycles'] / s / 1e6:.2f} MHz)")
except Exception as e:
    check("P4", False, f"no data ({type(e).__name__} {e})")
for n, s, d in out:
    print(f"{n:12} {s:5} {d}")
print(f"{sum(1 for x in out if x[1] == 'PASS')} pass, {sum(1 for x in out if x[1] == 'FAIL')} fail")
