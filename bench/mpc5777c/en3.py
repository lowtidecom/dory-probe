#!/usr/bin/env python3
"""endurance.md E8 (run 3): run 2's lines in one `dory serve` process. Usage: en3.py DORY OUTDIR [CYCLES]"""
import json, os, subprocess, sys
D, O = sys.argv[1], sys.argv[2]
N = int(sys.argv[3]) if len(sys.argv) > 3 else 300
P = ["--tap-enable", "GP8", "--khz", "5000"]
os.makedirs(O, exist_ok=True)
p = subprocess.Popen([D, "serve", "--probe", "1C3EB85637B5D9F5", "--core", "e200"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
hello = json.loads(p.stdout.readline())
n = 0
def req(cmd, args=()):
    global n
    n += 1
    p.stdin.write(json.dumps({"id": n, "command": cmd, "args": list(args) + P}) + "\n")
    p.stdin.flush()
    while True:
        v = json.loads(p.stdout.readline())
        if "event" not in v:
            return v
def ncf():
    req("e200 nexus write", ["0xC3F80000", "0xA", "--no-readback"])
    r = req("e200 nexus read", ["0xC3F80080", "4"])
    w = (r.get("result") or {}).get("words", ["err"])[0]
    if w not in ("0x00000000", "err"):
        req("e200 nexus write", ["0xC3F80090", "0xAB3498FE", "--no-readback"])
        req("e200 nexus write", ["0xC3F80080", w, "--no-readback"])
    return w
log = open(os.path.join(O, "log.tsv"), "w")
fails = 0
def line(name, r):
    global fails
    ok = r.get("ok") is True
    fails += not ok
    log.write(f"{name}\t{0 if ok else 1}\t{ncf()}\n")
    log.flush()
r = req("e200 reset")
line("start", r)
for c in range(1, N + 1):
    line(f"h{c}", req("e200 halt"))
    line(f"g{c}", req("e200 go"))
for c in range(1, N + 1):
    line(f"s{c}", req("e200 status"))
end = req("session")
p.stdin.close()
p.wait()
json.dump({"hello": hello, "session": end, "requests": n}, open(os.path.join(O, "session.json"), "w"))
log.close()
ev = [l.split("\t")[0] for l in open(os.path.join(O, "log.tsv")) if l.split("\t")[2].strip() != "0x00000000"]
print(f"requests {n}, fails {fails}, events {len(ev)}: {' '.join(ev)}")
