"""putback_glitch.py DORY PROBE OUT.jsonl: the put-back glitch on PD5 (wired to Dory's UART0 RX, GP5). `pkg set
PD5=high` drives it high, reads back, then puts everything back as found (PD5 an input). If ODR goes back to 0
before MODER does, PD5 drives low for a moment, and Dory's tap hears it as bytes (0x00 or a framing error). At
921600 baud a byte is 10.9 us, so a 47 us low is about four. Run with the dory before and after the pins.rs fix."""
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
for baud in (921600, 115200):
    req("uart read", ["--baud", str(baud), "--seconds", "0.05", "--since", "last read"])
    for i in range(5):
        r = req("pkg set", ["PD5=high", "--allow", "PD5"])
        got = req("uart read", ["--baud", str(baud), "--seconds", "0.2", "--since", "last read"])
        res = got.get("result", {})
        print(f"{baud:>6} run {i}: pkg set {'ok' if r['ok'] else r.get('error')}; tap {res.get('bytes')} bytes {res.get('text')!r}")
p.stdin.close(); p.wait(timeout=30)
