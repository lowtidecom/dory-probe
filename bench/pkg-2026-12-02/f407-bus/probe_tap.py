"""probe_tap.py DORY PROBE: is the session's tap hearing PD5 at 1200 baud? A 0.2 s low (a break), then 'U' bit-banged."""
import json, subprocess, sys
sys.stdout.reconfigure(encoding="utf-8")
dory, probe = sys.argv[1:3]
p = subprocess.Popen([dory, "serve", "--probe", probe], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, encoding="utf-8")
p.stdout.readline()
n = 0
def req(command, args):
    global n
    n += 1
    p.stdin.write(json.dumps({"id": n, "command": command, "args": args}) + "\n"); p.stdin.flush()
    while True:
        d = json.loads(p.stdout.readline())
        if d.get("id") == n and "event" not in d:
            return d
def heard(tag):
    r = req("uart read", ["--baud", "1200", "--seconds", "0.3", "--since", "last read"])
    t = (r.get("result") or {}).get("text", "")
    print(tag, r["ok"], t.encode("utf-8", "surrogatepass").hex(" "), (r.get("result") or {}).get("drops"))
heard("before")
r = req("pkg set", ["PD5=low", "--allow", "PD5", "--hold", "0.2"]); print("low", r["ok"])
heard("after low")
r = req("bus uart", ["UUUU", "--tx", "PD5", "--baud", "1200", "--allow", "PD5"]); print("uart", r["ok"], (r.get("result") or {}).get("seconds"), (r.get("error") or {}).get("message"))
heard("after UUUU")
p.stdin.close(); p.wait(timeout=30)
