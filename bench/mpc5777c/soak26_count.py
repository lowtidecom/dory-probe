"""Counts SOAK26's runs against its pre-registration (soak26.sh header)"""
import glob, json, os, re, sys
d = sys.argv[1]
tops = sorted(glob.glob(os.path.join(d, 'top-*.json')))
bad, etpu, hot, reads, secs = [], set(), {}, 0, 0.0
for p in tops:
    k = os.path.basename(p)[4:7]
    try:
        j = json.load(open(p, encoding='utf-8'))
    except Exception as e:
        bad.append(f'top {k}: no JSON ({e})'); continue
    if not j.get('ok') or j.get('warnings'):
        bad.append(f'top {k}: ok {j.get("ok")} warnings {j.get("warnings")} error {j.get("error")}'); continue
    r = j['result']; c0 = r['cores'][0]
    if c0['error'] or c0['reads'] != 2000 or c0['halted_reads'] or c0['reset_reads']:
        bad.append(f'top {k}: Core0 {c0["reads"]} reads, error {c0["error"]}, halted {c0["halted_reads"]}, reset {c0["reset_reads"]}')
    t = c0['targets'][0]['target'] if c0['targets'] else None
    hot[t] = hot.get(t, 0) + 1
    etpu.add(r['etpu_a']['error'])
    reads += c0['reads']; secs += r['seconds']
    e = open(p[:-5] + '.err', encoding='utf-8', errors='replace').read().strip()
    if e:
        bad.append(f'top {k} stderr: {e[:300]}')
panels = sorted(glob.glob(os.path.join(d, 'panel-*.txt')))
polls = failed = 0
states = {}
for p in panels:
    k = os.path.basename(p)[6:9]
    t = open(p, encoding='utf-8', errors='replace').read()
    m = re.search(r'(\d+) polls \((\d+) failed\)', t)
    if not m:
        bad.append(f'panel {k}: no summary line: {t[-300:]}'); continue
    polls += int(m.group(1)); failed += int(m.group(2))
    for l in t.split('\n'):
        if l.startswith('FCCU '):
            # STAT 5:4 are the EOUT pins, which toggle in NORMAL under dual-rail (e200_safety STAT_EOUT, W1)
            m2 = re.match(r'FCCU\s+(\S+)\s+STAT (0x[0-9a-f]+)\s+EOUT pins \d\d\s+(IRQ_STAT \S+)', l)
            states.setdefault('FCCU (EOUT masked)', set()).add(f'{m2.group(1)} STAT&~0x30 {int(m2.group(2), 16) & ~0x30:#x} {m2.group(3)}' if m2 else l)
            states.setdefault('EOUT pins', set()).add(l.split('EOUT pins ')[1][:2])
        for key in ('NCF_S', 'ERM ', 'lockstep'):
            if l.startswith(key):
                states.setdefault(key.strip(), set()).add(l)
        if re.search(r'wire error|halved|no word read|transport', l):
            bad.append(f'panel {k}: {l}')
print(f'top runs {len(tops)}, Core0 reads {reads} in {secs:.1f} s; hot target {hot}; eTPU_A errors seen: {etpu}')
print(f'panel runs {len(panels)}, polls {polls}, failed {failed}')
for k, v in states.items():
    print(f'{k}: {len(v)} distinct line(s): {sorted(v)}')
print(f'problems: {len(bad)}')
for b in bad[:40]:
    print('  ' + b)
