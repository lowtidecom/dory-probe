"""boot-writes.md: each hit's store worked out (address, value) from the code before the pc and r0-r31, then set
against the walk's write sites. Usage: python bw-score.py RUNDIR WALK.json SVD (needs `wsl ~/n-walk/dulsec`)"""
import json, os, re, subprocess, sys, glob, tempfile, collections, xml.etree.ElementTree as ET

run, walk, svd = sys.argv[1:4]
regs = {}
for per in ET.parse(svd).getroot().iter('peripheral'):
    base = int(per.findtext('baseAddress'), 0)
    for r in per.iter('register'):
        regs[base + int(r.findtext('addressOffset'), 0)] = per.findtext('name') + '.' + r.findtext('name')

def name(a):
    for k in range(0, 4):
        if a - k in regs:
            return regs[a - k] + ('' if k == 0 else f'+{k}')
    return f'{a:#010x}'

cache = {}
def dis(code, base):
    key = (code, base)
    if key not in cache:
        with tempfile.NamedTemporaryFile(delete=False, suffix='.bin', dir='.') as f:
            f.write(bytes.fromhex(code))
        wp = subprocess.run(['wsl', '-e', 'wslpath', '-a', os.path.abspath(f.name).replace('\\', '/')], capture_output=True, text=True).stdout.strip()
        out = subprocess.run(['wsl', '-e', 'bash', '-lc', f'~/n-walk/dulsec disasm {wp} --raw {base:#x} --isa vle --json'], capture_output=True, text=True).stdout
        os.unlink(f.name)
        cache[key] = [json.loads(l) for l in out.splitlines() if l.startswith('{"addr"')]
    return cache[key]

SIZE = {'w': 4, 'h': 2, 'b': 1}
def store(h):
    """(store pc, text, ea, value, size) or None"""
    pc = int(h['pc'], 16)
    g = [int(x, 16) for x in h['gprs']]
    code = h.get('code') or ''
    if len(code) != 16:
        return None
    for skip in (0, 2, 4, 6):
        for i in dis(code[2 * skip:], pc - 8 + skip):
            if i['addr'] + len(i['hex']) // 2 != pc or not i['ok']:
                continue
            m = re.match(r'(e_|se_)?st(w|h|b)(u?)(x?)\s+r(\d+),(.*)', i['text'])
            if not m:
                continue
            sz, upd, idx, rs, rest = SIZE[m.group(2)], m.group(3), m.group(4), int(m.group(5)), m.group(6)
            if idx:
                ra, rb = [int(x) for x in re.findall(r'r(\d+)', rest)]
                ea = g[ra] if upd else ((g[ra] if ra else 0) + g[rb]) & 0xFFFFFFFF
            else:
                d, ra = re.match(r'(-?\d+)\(r(\d+)\)', rest).groups()
                ea = g[int(ra)] if upd else ((g[int(ra)] if int(ra) or m.group(1) else 0) + int(d)) & 0xFFFFFFFF
            v = g[rs] & ((1 << (8 * sz)) - 1)
            return i['addr'], i['text'], ea, v, sz
    return None

w = json.load(open(walk))['coverage']['sites']
pred = collections.defaultdict(set)
for s in w:
    if s['kind'] == 'write':
        pred[s['register'].split('.')[0].rstrip('0123456789').rstrip('_') if s['register'].startswith('CMU') else s['register'].split('.')[0]].add((s['pc'], s['register'], s['reached']))

rows = []
for f in sorted(glob.glob(os.path.join(run, '*-b?.json'))):
    tag = os.path.basename(f)[:-5]
    j = json.load(open(f))
    for h in j.get('result', {}).get('hits', []):
        s = store(h)
        rows.append((tag, h['pc'], s))
seen = collections.defaultdict(set)
for tag, pc, s in rows:
    if s is None:
        print(f'{tag} pc {pc}: store not decoded')
        continue
    at, text, ea, v, sz = s
    print(f'{tag} store at {at:#010x} {text:24s} [{ea:#010x}] {name(ea):18s} = {v:#0{2 + 2 * sz}x}')
    seen[tag.rsplit('-', 1)[0]].add((at, name(ea)))
print()
walk_sites = {(s['pc'], s['register']) for s in w if s['kind'] == 'write'}
for rng, got in sorted(seen.items()):
    print(f'== {rng}: {len(got)} distinct (store pc, register)')
    for at, reg in sorted(got):
        hit = (at, reg) in walk_sites or any(p == at for p, _ in walk_sites)
        print(f'  {at:#010x} {reg:18s} {"in the walk" if (at, reg) in walk_sites else ("walk has this pc for another register" if hit else "NOT IN THE WALK")}')
