"""la_rates.py DORY PROBE OUTDIR (DORY: a build with la.rs's MAX_RATE_8/16 raised to 150e6, so the host lets the
rates past the promise through to be measured): docs/153 Q3, how fast a capture can go before samples are lost. In one `dory serve`
session, for each (pins, rate): arm GP0..GP(pins-1) on the next engine script, then `dory read` 256 KB of the F407's
flash through the engine (SWD block reads at 10 MHz, the data streaming back over USB while the capture runs), then
`la read`: did the FIFO overflow (RXSTALL), and do SWCLK's (GP2) pulses look like a clock at that rate.
Copied from bench/la-2026-12-03/rates for the flash/RAM change (2026-12-04): WORDS in the environment fills that
many words of the probe's buffer (63 K before, 75 K after), TARGET names the target in the docstring only."""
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

def gp2_pulses(path, count, bit=2):
    """GP2's high pulses inside the SWD bursts, in samples: the shortest, the commonest"""
    d = open(path, "rb").read()
    v = int.from_bytes(d, "little")
    total = len(d) * 8 // count
    s = [(v >> (k * count + bit)) & 1 for k in range(total)]
    runs, i = [], 0
    while i < total:
        j = i
        while j < total and s[j] == s[i]:
            j += 1
        if s[i] == 1 and i > 0 and j < total:
            runs.append(j - i)
        i = j
    if not runs:
        return None
    short = [r for r in runs if r < 20]
    common = max(set(short), key=short.count) if short else None
    return {"high_pulses": len(runs), "shortest": min(runs), "commonest_short": common}

plan = [(8, r) for r in (25e6, 50e6, 75e6, 150e6)] + [(16, r) for r in (12.5e6, 25e6, 37.5e6, 50e6, 75e6)] + [(4, 150e6), (1, 150e6)]
if os.environ.get("PLAN"):
    plan = [(int(x.split(":")[0]), float(x.split(":")[1])) for x in os.environ["PLAN"].split(",")]
reps = int(os.environ.get("REPS", "3"))
res = []
for pins, rate in plan:
    for k in range(reps):
        pinarg = "GP2" if pins == 1 else f"GP0-GP{pins - 1}"
        depth = int(os.environ["WORDS"]) * 32 // (pins if pins in (1, 2, 4, 8, 16, 32) else 16)
        a = req("la arm", ["--pins", pinarg, "--rate", str(int(rate)), "--trigger", "script", "--depth", str(depth)])
        if not a["ok"]:
            # past the promise: the host refuses it; arm it through the bare op anyway? no: note the refusal
            res.append({"pins": pins, "rate": rate, "rep": k, "refused": a["error"]["message"]})
            print(pins, rate, "refused by the host:", a["error"]["message"])
            break
        rd = req("read", ["0x08000000", "262144", "--out", os.path.join(outdir, "flash.bin"), "--khz", "10000"])
        path = os.path.join(outdir, f"gp0-{pins - 1}-{int(rate / 1e3)}k-{k}.bin")
        r = req("la read", ["--wait", "2", "--out", path])
        stalled = (not r["ok"]) and "overflowed" in r["error"]["message"]
        row = {"pins": pins, "rate": rate, "rep": k, "read_ok": rd["ok"], "la_ok": r["ok"], "stalled": stalled,
               "error": None if r["ok"] else r["error"]["message"]}
        if r["ok"]:
            row["swclk"] = gp2_pulses(path, pins, 0 if pins == 1 else 2)
        res.append(row)
        print(json.dumps(row))
json.dump(res, open(os.path.join(outdir, "summary.json"), "w", encoding="utf-8"), indent=1)
p.stdin.close(); p.wait(timeout=30)
