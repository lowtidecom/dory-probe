#!/usr/bin/env python3
"""Checks host/src/fake_map_5777c.rs and host/src/regs_5777c.rs against what their generators make from a dulse hw dir (G9567)

The hw dir is $DULSE_HW, else ../dulse/hw beside this checkout. With no SVD there it prints SKIP and the path it looked
for, and exits 0, so CI on GitHub (no dulse checkout) says so in its log rather than passing silently.
Usage: check_generated_5777c.py
"""
import os
import subprocess
import sys

here = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
hw = os.environ.get('DULSE_HW') or os.path.join(os.path.dirname(here), 'dulse', 'hw')
svd = os.path.join(hw, 'svd', 'nxp', 'MPC5777C.svd')
if not os.path.isfile(svd):
    print(f'SKIP G9567: no SVD at {svd} (set DULSE_HW to a dulse checkout\'s hw dir): fake_map_5777c.rs and regs_5777c.rs not checked')
    sys.exit(0)
bad = 0
for gen, args, out in [
    ('map_5777c_from_svd.py', [svd, hw], 'host/src/fake_map_5777c.rs'),
    ('regs_5777c_from_svd.py', [svd], 'host/src/regs_5777c.rs'),
]:
    got = subprocess.run([sys.executable, os.path.join(here, 'scripts', gen), *args], capture_output=True, check=True).stdout.decode('utf-8')
    with open(os.path.join(here, out), encoding='utf-8', newline='') as f:
        have = f.read()
    if got != have:
        print(f'{out} has drifted from {svd}: python3 scripts/{gen} {" ".join(args)} > {out}')
        bad = 1
    else:
        print(f'{out}: matches {svd}')
sys.exit(bad)
