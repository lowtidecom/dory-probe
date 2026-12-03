"""uart_tx_check.py DORY PROBE OUT.jsonl: docs/152 W9's UART check on the F407 board. PD5 (USART2 TX) is wired to Dory's
UART0 RX, so the core bit-bangs a line on PD5 (`dory bus uart`) and Dory's own UART tap, at the same baud, says what it
heard. One `dory serve` session: the tap is on all session and keeps every byte."""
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
ok = 0
for baud in [1200, 4800, 9600, 19200]:
    # the tap's baud follows the uart command's --baud; a short read sets it before the send
    req("uart read", ["--baud", str(baud), "--seconds", "0.05", "--since", "last read"])
    text = f"hello {baud}"
    r = req("bus uart", [text + "\r\n", "--tx", "PD5", "--baud", str(baud), "--allow", "PD5"])
    sent = r["result"] if r["ok"] else r.get("error")
    got = req("uart read", ["--baud", str(baud), "--seconds", "0.3", "--since", "last read"])
    heard = got["result"]["text"] if got.get("ok") else got.get("error")
    good = isinstance(heard, str) and (text + "\r\n") in heard
    ok += good
    print(f"{baud:>6}: sent {text!r}: {('bit cost %s us' % sent.get('bit_cost_us')) if isinstance(sent, dict) and 'bit_cost_us' in sent else sent}; Dory heard {heard!r} {'OK' if good else 'WRONG'}")
print(f"{ok} of 4 baud rates heard right")
p.stdin.close(); p.wait(timeout=30)
