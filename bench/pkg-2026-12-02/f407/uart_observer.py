"""uart_observer.py DORY PROBE OUT.jsonl: docs/152 W8's second observer on the F407 board, in one `dory serve` session
(the UART tap is on all session and keeps every byte). 1) The core drives PD5 (USART2 TX, wired to Dory's UART0 RX)
low for 0.5 s, then high: the tap should hear something (a 0x00 or a break) only around the low. 2) Dory's UART0 TX
(wired to PD6) sends 0x40 bytes at 300 baud, and the core reads PD6 while it does: it should read 0 some of the time,
and 1 when idle."""
import json, subprocess, sys, time
dory, probe, out = sys.argv[1:4]
p = subprocess.Popen([dory, "serve", "--probe", probe], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, encoding="utf-8")
log = open(out, "w", encoding="utf-8")
first = p.stdout.readline(); log.write(first)
n = 0
def req(command, args):
    global n
    n += 1
    p.stdin.write(json.dumps({"id": n, "command": command, "args": args}) + "\n"); p.stdin.flush()
    while True:
        line = p.stdout.readline()
        log.write(line); log.flush()
        d = json.loads(line)
        if d.get("id") == n and "event" not in d:
            return d
r = req("uart read", ["--since", "session start", "--seconds", "0.2"])
print("tap before:", r.get("result", {}).get("bytes") if r.get("ok") else r.get("error"))
r = req("pkg set", ["PD5=low", "--allow", "PD5", "--hold", "0.5"])
print("PD5 low:", r["ok"], [s["read"]["level"] for s in r["result"]["set"]] if r["ok"] else r.get("error"))
r = req("uart read", ["--since", "last read", "--seconds", "0.3"])
print("tap after PD5 low:", json.dumps(r.get("result"))[:600] if r.get("ok") else r.get("error"))
idle = req("pkg get", ["PD6"])
print("PD6 idle:", idle["result"]["pads"] if idle["ok"] else idle.get("error"))
r = req("uart send", ["@" * 40, "--baud", "300"])
print("send:", r["ok"], r.get("elapsed_ms"))
reads = []
t0 = time.time()
while time.time() - t0 < 1.5:
    g = req("pkg get", ["PD6"])
    reads.append(g["result"]["pads"][0]["level"] if g["ok"] else None)
print("PD6 while Dory sends:", reads)
p.stdin.close(); p.wait(timeout=20)
