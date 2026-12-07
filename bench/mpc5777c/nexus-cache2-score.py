"""Score nexus-cache2.sh (V5, V6 of nexus-cache.md). Usage: python3 nexus-cache2-score.py OUTDIR"""
import json
import sys
from pathlib import Path

o = Path(sys.argv[1])
M = 0x12345678
out = []


def res(name):
    return json.loads(next(o.glob(f"*-{name}.json")).read_text())


def r31(name):
    return res(name)["result"]["regs"]["gpr"][31]


def word(name):
    r = res(name)
    return int(r["result"]["words"][0], 16) if r.get("ok") else None


def check(n, ok, detail):
    out.append((n, "PASS" if ok else "FAIL", detail))


for b in ["K1", "K2", "K3"]:
    try:
        r3 = res(f"{b}-regs0")["result"]["regs"]["gpr"][3]
        l1, m1, m2, m3 = r31(f"{b}-l1csr0"), r31(f"{b}-mas1"), r31(f"{b}-mas2"), r31(f"{b}-mas3")
        check("V5", l1 & 1 and m1 == 0x80000100 and m2 == 0x50010000 and m3 == 0x4001003F, f"{b}: L1CSR0 {l1:#010x}; MAS1 {m1:#010x} MAS2 {m2:#010x} MAS3 {m3:#010x}")
        c = {k: word(f"{b}-{k}-0x40010800") for k in ("nexus", "cached", "bypass")}
        u = {k: word(f"{b}-{k}-0x40010880") for k in ("nexus", "cached", "bypass")}
        fmt = lambda d: ", ".join(f"{k} {v:#x}" if v is not None else f"{k} ERROR" for k, v in d.items())
        check("V6", c["nexus"] == M and c["cached"] == c["bypass"] != M, f"{b}: r3 {r3:#x}; C after the Nexus write: {fmt(c)}")
        check("V6 control", all(v == M for v in u.values()), f"{b}: U after the Nexus write: {fmt(u)}")
    except Exception as e:
        out.append(("block", "FAIL", f"{b}: no data ({type(e).__name__} {e})"))
for n, s, d in out:
    print(f"{n:10} {s:5} {d}")
print(f"{sum(1 for x in out if x[1] == 'PASS')} pass, {sum(1 for x in out if x[1] == 'FAIL')} fail")
