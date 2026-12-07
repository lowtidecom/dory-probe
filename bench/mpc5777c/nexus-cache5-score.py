"""Score nexus-cache5.sh (V7, V8 of nexus-cache.md). Usage: python3 nexus-cache5-score.py OUTDIR"""
import json
import sys
from pathlib import Path

o = Path(sys.argv[1])
out = []


def res(name):
    return json.loads(next(o.glob(f"*-{name}.json")).read_text())


def word(name):
    r = res(name)
    return int(r["result"]["words"][0], 16) if r.get("ok") else None


def check(n, ok, detail):
    out.append((n, "PASS" if ok else "FAIL", detail))


h = lambda x: "ERR" if x is None else hex(x)
for b in ["K1", "K2", "K3"]:
    try:
        n1, b2 = word(f"{b}-v8-n1"), word(f"{b}-v8-b2")
        check("V8", n1 == 0x33333333 and b2 == 0x44444444, f"{b}: Nexus read {h(n1)}, then bypass after the second write {h(b2)}")
        b1, b2, n2 = word(f"{b}-v7-b1"), word(f"{b}-v7-b2"), word(f"{b}-v7-n2")
        check("V7", b1 == 0x11111111 and b2 == 0x11111111 and n2 == 0x22222222, f"{b}: bypass {h(b1)}, after the second write bypass {h(b2)} nexus {h(n2)}")
        r3 = res(f"{b}-regs")["result"]["regs"]["gpr"][3]
        u0, u1, ub, un = word(f"{b}-u-n0"), word(f"{b}-u-n1"), word(f"{b}-u-b2"), word(f"{b}-u-n2")
        check("V7 control", u0 == u1 == un and ub is not None and abs(ub - r3) <= 2 and r3 > u0, f"{b}: U over Nexus {h(u0)} {h(u1)} {h(un)}; bypass {h(ub)}; r3 {r3:#x}")
    except Exception as e:
        out.append(("block", "FAIL", f"{b}: no data ({type(e).__name__} {e})"))
for n, s, d in out:
    print(f"{n:10} {s:5} {d}")
print(f"{sum(1 for x in out if x[1] == 'PASS')} pass, {sum(1 for x in out if x[1] == 'FAIL')} fail")
