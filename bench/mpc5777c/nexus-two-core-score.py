"""Score a nexus-two-core.sh run against the predictions in nexus-two-core.md. Usage: python3 nexus-two-core-score.py OUTDIR"""
import json
import sys
from pathlib import Path

o = Path(sys.argv[1])
LOOP0, LOOP1 = 0x4001005C, 0x400101AA
XTAL = 40e6
SWTA, SWTB = "0xFFF38000", "0xFFF34000"


def res(name):
    f = next(o.glob(f"*-{name}.json"))
    return json.loads(f.read_text())


def times():
    t = {}
    for line in (o / "times.txt").read_text().splitlines():
        p = line.split()
        t[p[1]] = (float(p[3].split("=")[1]), float(p[4].split("=")[1]))
    return t


T = times()
out = []


def check(n, ok, detail):
    out.append((n, "PASS" if ok else "FAIL", detail))


def reading(n, detail):
    out.append((n, "-", detail))


def guard(n, f, *a):
    """f(*a), or a FAIL naming what was missing (a command that failed has no result to score)"""
    try:
        f(*a)
    except Exception as e:
        out.append((n, "FAIL", f"{a[0] if a else ''}: no data ({type(e).__name__} {e})"))


def xs(name):
    w = res(f"{name}-x")["result"]["words"]
    return int(w[0], 16), int(w[2], 16)


def cores(name):
    return res(name)["result"]["cores"]


def skew(name):
    return res(name)["result"].get("tb_skew")


def ncf(name):
    w = res(f"{name}-ncf")["result"]["words"]
    return int(w[0], 16), int(w[1], 16)


# T1
def _blk1(b):
    c = cores(f"{b}-h1")
    pc0, pc1 = int(c[0]["pc"], 16), int(c[1]["pc"], 16)
    ok = all(x["halted"] for x in c) and LOOP0 <= pc0 <= LOOP0 + 0xA and LOOP1 <= pc1 <= LOOP1 + 0xA
    xc, xd, xe, xf = xs(f"{b}-c"), xs(f"{b}-d"), xs(f"{b}-e"), xs(f"{b}-f")
    check("T1", ok and xc == xd and xf[0] > xe[0] and xf[1] > xe[1], f"{b}: pcs {c[0]['pc']} {c[1]['pc']}; halted X {xc} {xd}; after go {xe} -> {xf}")


for b in ["A1", "A2", "A3"]:
    guard("block 1", _blk1, b)

# T2
def _blk2(b):
    h1, h2, h3, h4, h5 = (skew(f"{b}-h{k}") for k in (1, 2, 3, 4, 5))
    c1, c1b = cores(f"{b}-h1"), cores(f"{b}-h1b")
    frozen = all(abs(c1b[k]["tb"] - c1[k]["tb"]) <= 50 for k in (0, 1))
    check("T2", abs(h2 - h1) <= 200 and frozen, f"{b}: h1 {h1}, h2 {h2} (diff {h2 - h1}); TB 1 s later +{c1b[0]['tb'] - c1[0]['tb']} / +{c1b[1]['tb'] - c1[1]['tb']}")
    check("T2 control", h2 - h3 >= 100_000, f"{b}: sequential halt h3 {h3}, below h2 by {h2 - h3}")
    check("T2", abs(h4 - h3) <= 200, f"{b}: h4 {h4} (diff from h3 {h4 - h3})")
    check("T2 control", h5 - h4 >= 100_000, f"{b}: sequential go h5 {h5}, above h4 by {h5 - h4}")
    tb0 = cores(f"{b}-h2")[0]["tb"] - c1b[0]["tb"]
    reading("T2 TB rate", f"{b}: Core0's TB +{tb0} between h1 and h2 (one `go --both`, 1 s sleep, host {T[b + '-h2'][0] - T[b + '-go1'][1]:.3f} s)")


for b in ["A1", "A2", "A3"]:
    guard("block 2", _blk2, b)

# T3
B42, B10, B11, B9 = 1 << 10, 1 << 10, 1 << 11, 1 << 9
def _blk3(b):
    pre, att, mid, post = (ncf(f"{b}-{k}") for k in ("pre", "att", "mid", "post"))
    check("T3 A", not pre[1] & B42 and not att[1] & B42 and mid[1] & B42 and post[1] & B42, f"{b} halt --both: NCF_S1 pre {pre[1]:#x} attach {att[1]:#x} mid {mid[1]:#x} post {post[1]:#x}")
    check("T3 10/11", all(not s[0] & (B10 | B11) for s in (pre, att, mid, post)), f"{b}: NCF_S0 {pre[0]:#x} {att[0]:#x} {mid[0]:#x} {post[0]:#x}")


for b in ["A1", "A2", "A3"]:
    guard("block 3", _blk3, b)
def _blk4(b):
    pre, mid0, mid, post = (ncf(f"{b}-{k}") for k in ("pre", "mid0", "mid", "post"))
    check("T3 B", not pre[1] & B42 and not mid0[1] & B42 and mid[1] & B42 and post[1] & B42, f"{b} Core0 then Core1: NCF_S1 pre {pre[1]:#x} Core0 only {mid0[1]:#x} both {mid[1]:#x} post {post[1]:#x}")
    check("T3 10/11", all(not s[0] & (B10 | B11) for s in (pre, mid0, mid, post)), f"{b}: NCF_S0 {pre[0]:#x} {mid0[0]:#x} {mid[0]:#x} {post[0]:#x}")


for b in ["B1", "B2", "B3"]:
    guard("block 4", _blk4, b)
def _blk5(b):
    pre, mid, post = (ncf(f"{b}-{k}") for k in ("pre", "mid", "post"))
    check("T3 C", not pre[1] & B42 and mid[1] & B42 and post[1] & B42, f"{b} Core1 alone: NCF_S1 pre {pre[1]:#x} mid {mid[1]:#x} post {post[1]:#x}")
    check("T3 10/11", all(not s[0] & (B10 | B11) for s in (pre, mid, post)), f"{b}: NCF_S0 {pre[0]:#x} {mid[0]:#x} {post[0]:#x}")


for b in ["C1", "C2", "C3"]:
    guard("block 5", _blk5, b)


# T4
def swt(name, s):
    co = int(res(f"{name}-co-{s}")["result"]["words"][0], 16)
    ticks = 0xFFFFFFFF - co
    lo = T[f"{name}-off-{s}"][0] - T[f"{name}-on-{s}"][1]
    hi = T[f"{name}-off-{s}"][1] - T[f"{name}-on-{s}"][0]
    return ticks, lo, hi


def both(name):
    return [swt(name, s) for s in (SWTA, SWTB)]


def show(name):
    return ", ".join(f"{k} {t} ticks in {lo:.2f}-{hi:.2f} s" for k, (t, lo, hi) in zip("AB", both(name)))


def _blk6(b):
    check("T4 nothing", all(t < 400_000 for t, _, _ in both(f"{b}-nothing")), f"{b}: {show(b + '-nothing')}")
    r = both(f"{b}-running")
    check("T4 control", all(lo * XTAL * 0.95 <= t <= hi * XTAL * 1.05 for t, lo, hi in r), f"{b} running: {show(b + '-running')}")


for b in ["S1a", "S1b", "S1c", "S2a", "S2b", "S2c"]:
    guard("block 6", _blk6, b)
def _blk7(b):
    check("T4 step --both", all(t < 400_000 for t, _, _ in both(f"{b}-stepboth")), f"{b}: {show(b + '-stepboth')}")
    check("T4 nothing", all(t < 400_000 for t, _, _ in both(f"{b}-nothing2")), f"{b} before the one-core step: {show(b + '-nothing2')}")
    check("T4 ERR009856", all(t >= 0.5 * lo * XTAL for t, lo, _ in both(f"{b}-step0")), f"{b} step Core0: {show(b + '-step0')}")
    reading("T4 after", f"{b} after Core0's step: {show(b + '-after-step0')}")
    reading("T4 after", f"{b} after go + halt --both: {show(b + '-after-gohalt')}")


for b in ["S1a", "S1b", "S1c"]:
    guard("block 7", _blk7, b)
def _blk8(b):
    reading("T4 stuffed", f"{b} a stuffed load on Core0: {show(b + '-stuff0')}")
    reading("T4 after", f"{b} after the stuffed load: {show(b + '-after-stuff0')}")
    check("T4 ERR009856", all(t >= 0.5 * lo * XTAL for t, lo, _ in both(f"{b}-step1")), f"{b} step Core1: {show(b + '-step1')}")


for b in ["S2a", "S2b", "S2c"]:
    guard("block 8", _blk8, b)

# T5
def _t5():
    f0 = [int(x, 16) for x in res("E1-pcfifo0")["result"]["targets"]]
    f1 = [int(x, 16) for x in res("E1-pcfifo1")["result"]["targets"]]
    check("T5 pcfifo", all(x == LOOP0 for x in f0) and all(x == LOOP1 for x in f1), f"Core0 {sorted(set(map(hex, f0)))}, Core1 {sorted(set(map(hex, f1)))}")


    def rate(a, b):
        return (xs(b)[1] - xs(a)[1]) / (T[f"{b}-x"][0] - T[f"{a}-x"][0])


    free, prof = rate("E1-free0", "E1-free1"), rate("E1-p0", "E1-p1")
    tg = {int(x["target"], 16): x["count"] for x in res("E1-profile1")["result"]["targets"]}
    check("T5 profile", set(tg) == {LOOP1} and prof >= 0.99 * free, f"targets {[(hex(k), v) for k, v in tg.items()]}; X1 {free:.0f}/s before, {prof:.0f}/s during ({prof / free:.4f})")


    def cnt(name):
        r = res(name)
        if not r.get("ok"):
            return None, None, r.get("error", {}).get("message")
        rr = r["result"]
        return rr["count"], (rr.get("word") or {}).get("delta"), None


    c, d, e = cnt("E1-count-dac1")
    check("T5 count", c is not None and c == d, f"Core1 stores at X1: {c}, X1 +{d} {e or ''}")
    c, d, e = cnt("E1-count-dac1-x0")
    check("T5 control", c == 0 and d and d > 0, f"Core1 stores at X0: {c}, X0 +{d} {e or ''}")
    c, d, e = cnt("E1-count-insns1")
    check("T5 count", c is not None and abs(c - 3 * d) <= 3, f"Core1 instructions {c}, 3 x X1 +{d} = {3 * d if d else None} {e or ''}")


guard("T5", _t5)
guard("stock", lambda: reading("stock", f"after reset: {res('stock-status')['result'].get('osr')}, FIFO {sorted(set(res('stock-pcfifo')['result']['targets']))}"))

for n, s, d in out:
    print(f"{n:16} {s:5} {d}")
print(f"{sum(1 for x in out if x[1] == 'PASS')} pass, {sum(1 for x in out if x[1] == 'FAIL')} fail")
