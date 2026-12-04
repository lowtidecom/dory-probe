"""la_trigger_check.py DORY PROBE OUTDIR: docs/153's pin triggers on the F407 board, in one `dory serve` session. For
each case, arm GP0-GP7 on a low on GP5 (PD5, the UART), with or without part of the buffer kept from before it, then
`bus uart` sends on PD5 through the target's own USART2, then `la read`: where the trigger is, that GP5 is high
before it and low at it, and that the bytes decode."""
import json, os, subprocess, sys
sys.stdout.reconfigure(encoding="utf-8")
dory, probe, outdir = sys.argv[1:4]
os.makedirs(outdir, exist_ok=True)
p = subprocess.Popen([dory, "serve", "--probe", probe], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, encoding="utf-8")
log = open(os.path.join(outdir, "session.jsonl"), "w", encoding="utf-8")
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

out = []
for name, extra, depth in [("no-pre", [], "50ms"), ("pre-20", ["--pre", "20%"], "50ms"), ("pre-50-long", ["--pre", "50%"], "250ms")]:
    a = req("la arm", ["--pins", "GP0-GP7", "--rate", "1M", "--depth", depth, "--trigger", "low:GP5"] + extra)
    assert a["ok"], a
    b = req("bus uart", ["PD5", "--text", "hello trigger\r\n", "--baud", "115200", "--allow", "PD5"])
    vcd = os.path.join(outdir, f"{name}.vcd")
    r = req("la read", ["--wait", "3", "--pins", "GP5", "--out", vcd, "--uart", "GP5:115200"])
    res = r.get("result", {})
    row = {"case": name, "bus_ok": b["ok"], "la_ok": r["ok"], "error": r.get("error"), "samples": res.get("samples"),
           "trigger_sample": res.get("trigger_sample"), "complete": res.get("complete"),
           "pre_words": a["result"]["pre_words"], "uart": (res.get("decoded") or {}).get("uart", {}).get("text")}
    # GP5 at the trigger and just before, from the VCD back
    d = req("la decode", [vcd, "--pins", "GP5"])
    out.append(row)
    print(json.dumps(row))
json.dump(out, open(os.path.join(outdir, "summary.json"), "w", encoding="utf-8"), indent=1)
p.stdin.close(); p.wait(timeout=30)
