"""Score a nexus-jtag-only.sh run against the predictions in nexus-jtag-only.md. Usage: python3 nexus-jtag-only-score.py OUTDIR"""
import json
import sys
from pathlib import Path

o = Path(sys.argv[1])
LOOP, RET, F = 0x4001000C, 0x40010018, 0x4001001C


def res(name):
    f = next(o.glob(f"*-{name}.json"))
    return json.loads(f.read_text())


def times():
    t = {}
    for line in (o / "times.txt").read_text().splitlines():
        p = line.split()
        t[p[1]] = float(p[4].split("=")[1])
    return t


def var(name):
    return int(res(f"var-{name}")["result"]["words"][0], 16)


out = []


def check(n, ok, detail):
    out.append((n, "PASS" if ok else "FAIL", detail))


# C1
cyc = {F: RET, RET: LOOP, LOOP: F}
for k in "abc":
    r = res(f"c1-pcfifo-{k}")["result"]
    t = [int(x, 16) for x in r["targets"]]
    inset = all(x in cyc for x in t)
    order = inset and all(cyc[t[i]] == t[i + 1] for i in range(7))
    check("C1", r["core"] == "running" and inset and order, f"read {k}: {r['core']}, {' '.join(hex(x) for x in t)}")
ha, hb = res("c1-pcfifo-halted-a")["result"], res("c1-pcfifo-halted-b")["result"]
check("C1 control", ha["targets"] == hb["targets"] and ha["core"] == "halted", f"halted reads the same: {ha['targets'] == hb['targets']}")
for k in "ab":
    t = [int(x, 16) for x in res(f"stock-pcfifo-{k}")["result"]["targets"]]
    check("C1 control", not any(0x40010000 <= x <= 0x40010FFF for x in t), f"stock read {k}: {sorted(set(hex(x) for x in t))}")

# C2
t = times()
rate = lambda a, b: (var(b) - var(a)) / (t[f"var-{b}"] - t[f"var-{a}"])
free = (rate("free0", "free1") + rate("free2", "free3")) / 2
fifo, halt = rate("fifo0", "fifo1") / free, rate("halt0", "halt1") / free
check("C2", fifo >= 0.99, f"free {free:.0f} passes/s; PC FIFO profile {fifo:.4f} of it")
check("C2 control", halt < 0.8, f"halting profile {halt:.4f} of it")

# C3
p = res("c2-profile-fifo")["result"]
tg = {int(x["target"], 16): x["count"] for x in p["targets"]}
n = sum(tg.values())
share = {hex(a): round(100 * c / n, 1) for a, c in tg.items()}
check("C3", set(tg) <= {LOOP, RET, F} and all(20 <= 100 * c / n <= 47 for c in tg.values()) and len(tg) == 3, f"{n} reads: {share}")
sp = res("stock-profile-fifo")["result"]["targets"]
check("C3 control", not any(0x40000000 <= int(x["target"], 16) < 0x40080000 for x in sp), f"stock: {[(x['target'], x['count']) for x in sp[:4]]}")


def cnt(name):
    r = res(name)
    if not r.get("ok"):
        return None, None, r.get("error", {}).get("message"), []
    rr = r["result"]
    return rr["count"], (rr.get("word") or {}).get("delta"), None, [x["count"] for x in rr["readings"]]


def show(name):
    c, d, e, rd = cnt(name)
    return f"count {c}, VAR +{d}" + (f", error {e}" if e else "") + f", running reads {rd}"


c, d, e, _ = cnt("c4-dac-var-write")
check("C4", c is not None and c == d, show("c4-dac-var-write"))
c2, d2, _, _ = cnt("c4-ctl-dac-104-write")
check("C4 control", c2 == 0 and d2 and d2 > 0, show("c4-ctl-dac-104-write"))
c3, d3, _, _ = cnt("c4-ctl-dac-104-read")
check("C4 control", c3 is not None and c3 == d3, show("c4-ctl-dac-104-read"))
c, d, _, _ = cnt("c5-insns")
check("C5", c is not None and abs(c - 6 * d) <= 6, show("c5-insns") + (f"; 6 x VAR = {6 * d}" if d else ""))
c, d, _, _ = cnt("c6-iac-loop")
check("C6", c is not None and abs(c - d) <= 1, show("c6-iac-loop"))
c, d, _, _ = cnt("c6-ctl-iac-blr")
check("C6 control", c is not None and abs(c - d) <= 1, show("c6-ctl-iac-blr"))
c, d, _, _ = cnt("c6-ctl-iac-never")
check("C6 control", c == 0, show("c6-ctl-iac-never"))
c, d, _, _ = cnt("c7-irqs-loop")
check("C7", c == 0, show("c7-irqs-loop"))
out.append(("C7 reading", "-", show("stock-irqs")))
out.append(("reading", "-", show("stock-insns")))
for name in ["c4-dac-var-write", "c4-ctl-dac-104-read", "c5-insns", "c6-iac-loop", "c6-ctl-iac-blr"]:
    _, _, e, rd = cnt(name)
    check("C9", e is None and all(a <= b for a, b in zip(rd, rd[1:])) and len(rd) > 0, f"{name}: {rd}, reread {res(name).get('result', {}).get('reread')}")

# C8
w = res("c8-watch-var-write")
check("C8", w["ok"] and w["result"]["latch"]["hit_s"] < 0.1 and not w["result"]["latch"]["saw_halt"], f"VAR store: {w['result']['latch']}")
for name, want in [("c8-ctl-watch-140-write", False), ("c8-ctl-watch-var-read", False), ("c8-ctl-watch-104-read", True)]:
    r = res(name)["result"]
    check("C8 control", r["hit"] == want and not r["latch"]["saw_halt"], f"{name}: hit {r['hit']}, {r['latch']}")
check("C8", var("watch1") > var("watch0") and not res("c8-status")["result"]["halted"], f"VAR {var('watch0'):#x} -> {var('watch1'):#x}, running after")

for n, s, d in out:
    print(f"{n:12} {s:5} {d}")
print(f"{sum(1 for x in out if x[1] == 'PASS')} pass, {sum(1 for x in out if x[1] == 'FAIL')} fail")
