#!/usr/bin/env python3
# PW30 (N, coordinator's job before list 30 item work, 2026-12-07): where is the owner's wire from the EMIOS14 net
# (pad 193, JP6 pin 2 / LED1)? H's P404: pad 193 drives, pad 198 only follows its own pull.
# bscan SAMPLE can't read a pad's level on this part (G8469: the 560 cells have no pad capture), so this reads the
# SIU's GPDI instead, with the stock image running, over Nexus, nothing halted.
# Writes: PCR193 = 0x0300 (GPIO, OBE + IBE, no pull) and GPDO193, the only pad driven; IBE (0x0100) set on every
# other listed pad that has it clear, so its GPDI shows the pad (no change to PA, OBE or the pulls). Pads 440 and 450
# aren't in the part file's list, so they're never touched. Every PCR word and GPDO word goes back as read, checked.
# Pad 193 toggled 1,0 x4 (8 levels), every listed pad's GPDI read at each level.
# Pre-registered: at most one pad besides 193 follows all 8 levels (the wire's other end; none = no contact); pads
# held by the board (straps, PHY, SBC) never follow; FCCU unchanged (NCF 42/43 only).
# Usage: pw30.py DORY NAMESFILE OUTDIR
import json, subprocess, sys, os
D, NAMES, O = sys.argv[1:4]
P = ['--fake', 'e200z7'] if os.environ.get('PW30_FAKE') else ['--probe', '1C3EB85637B5D9F5', '--tap-enable', 'GP8', '--khz', '6000']
names = open(NAMES).read().strip()
os.makedirs(O, exist_ok=True)
log = open(O + '/pw30.txt', 'a')
def dory(*a, js=False):
    cmd = [D, *a, *P] + (['--json'] if js else [])
    r = subprocess.run(cmd, capture_output=True, text=True)
    log.write('$ dory ' + ' '.join(a) + (' --json' if js else '') + '\n' + (r.stdout if not js else '') + r.stderr + f'(rc {r.returncode})\n')
    log.flush()
    if r.returncode != 0:
        raise SystemExit(f'failed: {a}: {r.stderr.strip()}')
    return json.loads(r.stdout) if js else r.stdout
def pads():
    return {p['pad']: p for p in dory('e200', 'pins', names, js=True)['result']['pads']}
def rd(a):
    out = dory('e200', 'nexus', 'read', hex(a), '4')
    return int(out.split(':')[1].split()[0], 16)
def wr(a, v):
    dory('e200', 'nexus', 'write', hex(a), f'0x{v:08X}')
SIU = 0xC3F90000
pcra = lambda n: SIU + 0x40 + 2 * n
dory('e200', 'safety')
base = pads()
json.dump(base, open(O + '/base.json', 'w'), indent=1)
# the new PCRs
new = {n: (0x0300 if n == 193 else int(p['pcr'], 16) | 0x0100) for n, p in base.items()}
words = sorted({pcra(n) & ~3 for n in base if int(base[n]['pcr'], 16) != new[n]})
gw = (SIU + 0x600 + 193) & ~3
g0 = rd(gw)
sh = 8 * (3 - (193 & 3))
w0 = {}
restored = False
try:
    wr(gw, g0 & ~(0xFF << sh))                       # GPDO193 0 before it drives
    for a in words:
        w0[a] = rd(a)
        hi, lo = (a - SIU - 0x40) // 2, (a - SIU - 0x40) // 2 + 1
        v = w0[a]
        if hi in new: v = (v & 0x0000FFFF) | (new[hi] << 16)
        if lo in new: v = (v & 0xFFFF0000) | new[lo]
        wr(a, v)
    lv = [1, 0, 1, 0, 1, 0, 1, 0]
    seen = []
    for l in lv:
        wr(gw, (g0 & ~(0xFF << sh)) | (l << sh))
        seen.append({n: p['gpdi'] for n, p in pads().items()})
    json.dump(seen, open(O + '/levels.json', 'w'))
    fol = [n for n in base if all(s[n] == l for s, l in zip(seen, lv))]
    inv = [n for n in base if all(s[n] == 1 - l for s, l in zip(seen, lv))]
    moved = [n for n in base if len({s[n] for s in seen}) > 1 and n not in fol and n not in inv]
    res = f'levels {lv}\nfollow 193: {[(n, base[n]["name"]) for n in fol]}\ninverse: {[(n, base[n]["name"]) for n in inv]}\nmoved otherwise: {[(n, base[n]["name"], [s[n] for s in seen]) for n in moved]}\n'
    print(res); log.write(res)
finally:
    for a, v in w0.items():                          # PCR193 back first, so it stops driving, then the rest
        if pcra(193) & ~3 == a: wr(a, v)
    for a, v in w0.items():
        if pcra(193) & ~3 != a: wr(a, v)
    wr(gw, g0)
    after = pads()
    bad = [n for n in base if after[n]['pcr'] != base[n]['pcr'] or after[n]['gpdo'] != base[n]['gpdo']]
    msg = f'put back: {"all PCRs and GPDOs as read" if not bad else "DIFFER " + str(bad)}\n'
    print(msg); log.write(msg)
    dory('e200', 'safety')
    dory('e200', 'status')
