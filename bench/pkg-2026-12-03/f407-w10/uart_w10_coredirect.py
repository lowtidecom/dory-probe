"""uart_w10_coredirect.py DORY PROBE OUT.jsonl: uart_w10_check.py with only core-direct runs (W9's probe-side
bit-bang, engine DELAYs between edges) at 1200-9600, to see the engine DELAY fix (a1b0759) on a reflashed Dory. PD5
to Dory GP5, Dory's own tap listens, one `dory serve` session."""
import json, subprocess, sys
sys.stdout.reconfigure(encoding="utf-8")
dory, probe, out = sys.argv[1:4]
p = subprocess.Popen([dory, "serve", "--probe", probe], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, encoding="utf-8")
log = open(out, "w", encoding="utf-8")
log.write(p.stdout.readline())
n = 0
def req(command, args):
    global n
    n += 1
    p.stdin.write(json.dumps({"id": n, "command": command, "args": args}) + "\n"); p.stdin.flush()
    while True:
        line = p.stdout.readline(); log.write(line); log.flush()
        d = json.loads(line)
        if d.get("id") == n and "event" not in d:
            return d
runs = [(1200, ["--via", "core-direct"]), (2400, ["--via", "core-direct"]), (4800, ["--via", "core-direct"]), (9600, ["--via", "core-direct"])]
ok = 0
for baud, extra in runs:
    # the tap's baud follows uart read's --baud; a short read sets it before the send
    req("uart read", ["--baud", str(baud), "--seconds", "0.05", "--since", "last read"])
    text = f"hello {baud}"
    r = req("bus uart", ["PD5", "--text", text + "\r\n", "--baud", str(baud), "--allow", "PD5", *extra])
    if r["ok"]:
        sp = r["result"].get("speed", {})
        sent = f"{sp.get('engine')} {sp.get('rate')}"
    else:
        sent = r.get("error")
    got = req("uart read", ["--baud", str(baud), "--seconds", str(max(0.6, 40 * len(text) / baud)), "--since", "last read"])
    heard = got["result"]["text"] if got.get("ok") else got.get("error")
    good = isinstance(heard, str) and (text + "\r\n") in heard
    ok += good
    print(f"{baud:>6} {' '.join(extra) or 'routine'}: {sent}; Dory heard {heard!r} {'OK' if good else 'WRONG'}")
print(f"{ok} of {len(runs)} heard right")
p.stdin.close(); p.wait(timeout=30)
