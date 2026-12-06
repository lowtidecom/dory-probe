"""Score nexus-err009856.sh (T6 of nexus-two-core.md). Usage: python3 nexus-err009856-score.py OUTDIR"""
import json
import sys
from pathlib import Path

o = Path(sys.argv[1])
SWTA, SWTB = "0xFFF38000", "0xFFF34000"
T = {}
for line in (o / "times.txt").read_text().splitlines():
    p = line.split()
    T[p[1]] = (float(p[3].split("=")[1]), float(p[4].split("=")[1]))


def res(name):
    return json.loads(next(o.glob(f"*-{name}.json")).read_text())


out = []
for b in ["V1", "V2", "V3"]:
    for v in ["none", "stepboth", "step0", "step0x10", "step1", "running"]:
        name = f"{b}-{v}"
        try:
            for s, k in ((SWTA, "A"), (SWTB, "B")):
                ticks = 0xFFFFFFFF - int(res(f"{name}-co-{s}")["result"]["words"][0], 16)
                t0s, t0e = T[f"{name}-on-{s}"]
                t2s, t2e = T[f"{name}-off-{s}"]
                if v == "running":
                    ok, why = ticks >= 15.5e6 * (t2s - t0e), f">= {15.5e6 * (t2s - t0e):.0f}"
                else:
                    t1e = T[f"{name}-halt"][1]
                    ok, why = ticks <= 16.5e6 * (t1e - t0s), f"<= {16.5e6 * (t1e - t0s):.0f} (on to halted), the whole window {16e6 * (t2s - t0e):.0f}"
                out.append((f"T6 {v} {k}", "PASS" if ok else "FAIL", f"{b}: {ticks} ticks, {why}"))
        except Exception as e:
            out.append((f"T6 {v}", "FAIL", f"{b}: no data ({type(e).__name__} {e})"))
for n, s, d in out:
    print(f"{n:16} {s:5} {d}")
print(f"{sum(1 for x in out if x[1] == 'PASS')} pass, {sum(1 for x in out if x[1] == 'FAIL')} fail")
