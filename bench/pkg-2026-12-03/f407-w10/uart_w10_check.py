"""uart_w10_check.py DORY PROBE OUT.jsonl: docs/152 W10's UART check on the F407 board. PD5 (USART2 TX AF7) is wired
to Dory's UART0 RX (GP5), so `dory bus uart PD5` sends a line from the on-target routine, on USART2 or (--bang) the
cycle-counter bit-bang, and Dory's own tap at the same baud says what it heard. core-direct (the W9 probe-side
bit-bang) at 9600 for comparison. One `dory serve` session: the tap is on all session and keeps every byte."""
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
runs = [(9600, []), (115200, []), (9600, ["--bang"]), (115200, ["--bang"]), (1200, []), (460800, []), (9600, ["--via", "core-direct"])]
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
