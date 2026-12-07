"""Score a soak run (soak.md). Usage: python3 soak-score.py OUTDIR"""
import json
import sys
from pathlib import Path

o = Path(sys.argv[1])
IDLE = 0x0081AB2E
out = []


def res(d, name):
    return json.loads(next(d.glob(f"*-{name}.json")).read_text())


def words(d, name):
    return [int(x, 16) for x in res(d, name)["result"]["words"]]


def check(n, ok, detail):
    out.append((n, "PASS" if ok else "FAIL", detail))


samples = sorted(p for p in o.iterdir() if p.is_dir() and p.name.isdigit())
first = None
osr, share, ncfs, erm, hits, bad = [], [], [], [], [], []
for d in samples:
    try:
        osr.append(res(d, "status")["result"].get("osr"))
        t = res(d, "profile")["result"]["targets"]
        tot = sum(x["count"] for x in t)
        share.append(sum(x["count"] for x in t if int(x["target"], 16) == IDLE) / tot if tot else 0)
        n = words(d, "ncf")
        ncfs.append(n)
        first = first or n
        erm.append((words(d, "erm-sr")[0], words(d, "erm-ear")))
        hits.append(res(d, "watch")["result"].get("hit"))
    except Exception as e:
        bad.append(f"{d.name}: {type(e).__name__} {e}")
check("S1", all(x == "0x201" for x in osr) and not bad, f"{len(samples)} samples, OSR {sorted(set(map(str, osr)))}; missing {bad}")
check("S2", share and min(share) >= 0.95, f"idle share min {min(share):.4f} max {max(share):.4f}" if share else "none")
ch = [(samples[k].name, [hex(x) for x in n]) for k, n in enumerate(ncfs) if n != first]
check("S3", not ch, f"first NCF_S0-S3 {[hex(x) for x in first or []]}; samples that differ: {ch[:5]}")
check("S4", all(sr == 0 for sr, _ in erm), f"ERM SR0 {sorted(set(hex(sr) for sr, _ in erm))}; EAR/SYN first {[hex(x) for x in erm[0][1]] if erm else None}")
check("S5", all(h is False for h in hits), f"watch hits {sum(1 for h in hits if h)} of {len(hits)}")
e = o / "end"
if e.exists():
    try:
        h1 = res(e, "halt1")
        n = words(e, "ncf")
        out.append(("S3 control", "-" if not h1.get("ok") else ("PASS" if n[1] & 0x400 else "FAIL"), f"halt --cpu 1 ok {h1.get('ok')} {(h1.get('error') or {}).get('message', '')}; NCF_S1 after {n[1]:#x} (42 = 0x400)"))
    except Exception as ex:
        out.append(("S3 control", "FAIL", f"no data {ex}"))
for n, s, d in out:
    print(f"{n:10} {s:5} {d}")
print(f"{sum(1 for x in out if x[1] == 'PASS')} pass, {sum(1 for x in out if x[1] == 'FAIL')} fail")
