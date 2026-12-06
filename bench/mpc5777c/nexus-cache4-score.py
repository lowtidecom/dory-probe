"""Readings of nexus-cache4.sh: does U move after each step's go, and where the core is. Usage: python3 nexus-cache4-score.py OUTDIR"""
import json
import sys
from pathlib import Path

o = Path(sys.argv[1])


def res(name):
    return json.loads(next(o.glob(f"*-{name}.json")).read_text())


def word(name):
    r = res(name)
    return int(r["result"]["words"][0], 16) if r.get("ok") else None


for b in ["K1", "K2", "K3"]:
    for s in ["none", "none2", "bypassC", "cachedC", "mmuC", "bypassU", "regs"]:
        k = f"{b}-{s}"
        try:
            u0, u1 = word(f"{k}-u0"), word(f"{k}-u1")
            f = res(f"{k}-faults").get("result", {}).get("faults", {})
            r = res(f"{k}-regs").get("result", {}).get("regs", {})
            fifo = sorted(set(res(f"{k}-pcfifo").get("result", {}).get("targets", [])))
            moving = u0 is not None and u1 is not None and u1 > u0
            print(f"{k:14} {'runs ' if moving else 'STOPS'} U {u0} -> {u1}; pc {f.get('pc')} esr {f.get('esr')} srr0 {f.get('srr0')} mcsr {f.get('mcsr')} r3 {r.get('gpr', [0]*4)[3]:#x}; fifo {fifo}")
        except Exception as e:
            print(f"{k:14} no data ({type(e).__name__} {e})")
