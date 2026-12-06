"""Score an ncf9.sh run (ncf9.md). Usage: python3 ncf9-score.py OUTDIR"""
import json
import sys
from collections import Counter, defaultdict
from pathlib import Path

o = Path(sys.argv[1])


def res(name):
    return json.loads(next(o.glob(f"*-{name}.json")).read_text())


def words(name):
    return [int(x, 16) for x in res(name)["result"]["words"]]


# times.txt: "n name rc=.. t0=.. t1=.." or "- name t=.."
win = {}
for line in (o / "times.txt").read_text().splitlines():
    p = line.split()
    if p[0] == "-":
        t = float(p[2].split("=")[1])
        win[p[1]] = (t, t)
    else:
        win[p[1]] = (float(p[3].split("=")[1]), float(p[4].split("=")[1]))

out = []
for b in (sys.argv[2:] or ["A1", "A2", "A3"]):
    try:
        # heartbeat pairs: host mid-time of each read, TBL it returned (TBL wraps at 2^32: unwrap)
        pts = []
        for n in [f"{b}-hb0"] + [f"{b}-R{k}" for k in (1, 2, 3)] + [f"{b}-hb1"]:
            if not list(o.glob(f"*-{n}.json")):
                continue
            r = res(n)
            if r.get("ok"):
                t0, t1 = win[n]
                pts.append(((t0 + t1) / 2, int(r["result"]["words"][0], 16)))
        base = pts[0][1]
        un = lambda v: (v - base) % (1 << 32)
        xs, ys = [p[0] for p in pts], [un(p[1]) for p in pts]
        mx, my = sum(xs) / len(xs), sum(ys) / len(ys)
        rate = sum((x - mx) * (y - my) for x, y in zip(xs, ys)) / sum((x - mx) ** 2 for x in xs)
        t_of = lambda v: mx + (un(v) - my) / rate
        resid = max(abs(t_of((base + y) % (1 << 32)) - x) for x, y in zip(xs, ys))
        log = words(f"{b}-log")
        nev = log[0]
        ev = [(log[4 + 2 * k], log[5 + 2 * k]) for k in range(min(nev, 64))]
        out.append(f"{b}: {nev} events, {log[2]} passes; TB {rate / 1e6:.3f} MHz from {len(pts)} heartbeat reads (worst residual {resid * 1000:.0f} ms)")
        t_start = win[f"{b}-runram"][1]
        per = defaultdict(list)
        stray = []
        for tb, s0 in ev:
            t = t_of(tb)
            hit = [n for n, (a, z) in win.items() if n.startswith(b + "-") and a - 0.05 <= t <= z + 0.5]
            if hit:
                per[hit[0]].append((round(t - win[hit[0]][0], 3), hex(s0)))
            else:
                stray.append((round(t - t_start, 2), hex(s0)))
        for n in sorted(win, key=lambda n: win[n][0]):
            if n.startswith(b + "-"):
                out.append(f"  {n:14} {len(per[n])} {per[n]}")
        out.append(f"  outside every command (s after run-ram ended): {stray}")
    except Exception as e:
        out.append(f"{b}: no data ({type(e).__name__} {e})")
print("\n".join(out))
