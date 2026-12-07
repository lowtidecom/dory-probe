"""Run 7 of ncf9.md: NCF reads with the core halted, one process each (proc) or all in one `dory serve` (serve).
Usage: python3 -I ncf9g.py DORY MODE N OUT.jsonl [SLEEP_S]"""
import json
import subprocess
import sys
import time

dory, mode, n, out = sys.argv[1], sys.argv[2], int(sys.argv[3]), sys.argv[4]
pause = float(sys.argv[5]) if len(sys.argv) > 5 else 0.0
PROBE = ["--probe", "1C3EB85637B5D9F5", "--tap-enable", "GP8"]
KHZ = ["--khz", "5000"]
OPS = {
    "op10": ("e200 nexus write", ["0xC3F80000", "0xA", "--no-readback"]),
    "ncf": ("e200 nexus read", ["0xC3F80080", "8"]),
    "key": ("e200 nexus write", ["0xC3F80090", "0xAB3498FE", "--no-readback"]),
    "w1c": ("e200 nexus write", ["0xC3F80080", "0x200", "--no-readback"]),
}

if mode == "serve":
    sv = subprocess.Popen([dory, "serve"] + PROBE, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
    sv.stdout.readline()  # the session's facts
    rid = 0

    def run(op):
        global rid
        rid += 1
        cmd, args = OPS[op]
        sv.stdin.write(json.dumps({"id": rid, "command": cmd, "args": args + KHZ}) + "\n")
        sv.stdin.flush()
        while True:
            v = json.loads(sv.stdout.readline())
            if "event" not in v:
                return v
else:
    def run(op):
        cmd, args = OPS[op]
        p = subprocess.run([dory] + cmd.split() + args + PROBE + KHZ + ["--json"], capture_output=True, text=True)
        return json.loads(p.stdout)

with open(out, "w") as f:
    for i in range(n):
        t = time.time()
        a = run("op10")
        r = run("ncf")
        w = r["result"]["words"] if r.get("ok") else None
        rec = {"i": i, "t": t, "ok": bool(a.get("ok")) and w is not None, "words": w}
        if w and int(w[0], 16) & 0x200:
            rec["cleared"] = [run("key").get("ok"), run("w1c").get("ok")]
        f.write(json.dumps(rec) + "\n")
        f.flush()
        time.sleep(pause)
if mode == "serve":
    sv.stdin.close()
    sv.wait()
