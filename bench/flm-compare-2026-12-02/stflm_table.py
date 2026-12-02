import json, glob, os, sys
d = sys.argv[1]
print('| routine | region | step | sectors | erase s | program s | verify s | total s | ok |')
print('|---|---|---|---|---|---|---|---|---|')
for f in sorted(glob.glob(os.path.join(d, 'json', '*.json'))):
    tag = os.path.basename(f)[3:-5]
    who, reg, step = tag.split('-')
    try:
        j = json.load(open(f))
    except Exception as e:
        print(f'| {who} | {reg} | {step} | bad json | | | | | no |'); continue
    r = j.get('result') or {}
    rep = r.get('report') or {}
    acts = ''
    if 'plan' in r:
        from collections import Counter
        c = Counter(s['action'] for s in r['plan']['sectors'])
        acts = ', '.join(f'{n} {a}' for a, n in c.items())
    er = r.get('erased') or []
    if step == 'erase':
        acts = f"{len(er)} erased"
    g = lambda k: f"{rep[k]:.3f}" if isinstance(rep.get(k), (int, float)) else ''
    es = g('erase_s') or (' + '.join(f"{x['erase_s']:.3f}" for x in er) if er else '')
    print(f"| {who} | {reg} | {step} | {acts} | {es} | {g('program_s')} | {g('verify_s')} | {j.get('elapsed_ms',0)/1000:.2f} | {'yes' if j.get('ok') else 'NO'} |")
