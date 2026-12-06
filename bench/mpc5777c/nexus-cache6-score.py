"""Score run 6's nexus-cache5.sh pass with the fixed OCR bits (V7', V8, V9 of nexus-cache.md). Usage: python3 nexus-cache6-score.py OUTDIR"""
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
        check("V8", n1 == 0x33333333 and b2 == 0x44444444, f"{b}: Nexus {h(n1)}, bypass after the second write {h(b2)}")
        b1, b2, n2 = word(f"{b}-v7-b1"), word(f"{b}-v7-b2"), word(f"{b}-v7-n2")
        check("V7'", b1 == 0x11111111 and b2 == 0x22222222 and n2 == 0x22222222, f"{b}: bypass {h(b1)}, then {h(b2)}, nexus {h(n2)}")
        u0, u1 = word(f"{b}-u-n0"), word(f"{b}-u-n1")
        check("V9", u0 is not None and u1 is not None and u1 > u0, f"{b}: U over Nexus after a bypass read of U and go: {h(u0)} -> {h(u1)}")
    except Exception as e:
        out.append(("block", "FAIL", f"{b}: no data ({type(e).__name__} {e})"))
for n, s, d in out:
    print(f"{n:6} {s:5} {d}")
print(f"{sum(1 for x in out if x[1] == 'PASS')} pass, {sum(1 for x in out if x[1] == 'FAIL')} fail")
