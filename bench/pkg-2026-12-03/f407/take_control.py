"""Take control (pkg take/release) on the F407 custom board, through dory serve

1. one session: why, pkg get (no setup), pkg take, pkg get, pkg set PD7=low (board file: floats, so driven), PE2=up,
   go (refused), pkg release, why
2. a session killed while it holds: why from a fresh process (halted), the temp folder's record, then pkg release
   from a fresh process puts it back

usage: python take_control.py DORY.exe PROBE BOARD.csv  (prints JSON lines with a '>' or '<' in front)
"""
import json, os, subprocess, sys, tempfile, time

dory, probe, board = sys.argv[1:4]


def session():
    p = subprocess.Popen([dory, "serve", "--probe", probe], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, encoding="utf-8")
    first = json.loads(p.stdout.readline())
    print("< session", json.dumps({k: first["session"].get(k) for k in ("probe", "level", "pins_held", "left_hold")}))
    return p


n = 0


def ask(p, command, args=None):
    global n
    n += 1
    p.stdin.write(json.dumps({"id": n, "command": command, "args": args or []}) + "\n")
    p.stdin.flush()
    while True:
        v = json.loads(p.stdout.readline())
        if "event" not in v:
            break
    print(">", command, " ".join(args or []))
    r = v.get("result", {})
    short = {k: r[k] for k in r if k not in ("pads", "record")}
    if "pads" in r:
        modes = {}
        for x in r["pads"]:
            modes[x.get("mode")] = modes.get(x.get("mode"), 0) + 1
        short["pad_modes"] = modes
        short["some"] = {x["pin"]: [x.get("mode"), x.get("pull"), x.get("level")] for x in r["pads"] if x["pin"] in ("PD5", "PD7", "PE2", "PA13", "PC13")}
    print("<", json.dumps({"ok": v.get("ok"), "error": v.get("error"), "result": short, "warnings": v.get("warnings")}))
    return v


def one(args):
    r = subprocess.run([dory, *args, "--probe", probe, "--json"], capture_output=True, text=True, encoding="utf-8")
    v = json.loads(r.stdout)
    print("> dory", " ".join(args))
    print("<", json.dumps({"ok": v.get("ok"), "error": v.get("error"), "result": v.get("result")}))
    return v


B = ["--board", board]
print("# 1: one session")
p = session()
ask(p, "why")
ask(p, "pkg get", B)
ask(p, "pkg take", B)
ask(p, "why")
ask(p, "pkg get", B)
ask(p, "pkg set", ["PD7=low", "PE2=up"] + B)
ask(p, "pkg set", ["PD7=high"] + B)
ask(p, "pkg get", ["PD7", "PE2"] + B)
ask(p, "go")
ask(p, "pkg release")
ask(p, "why")
p.stdin.close()
p.wait(timeout=20)

print("# 2: the session killed while it holds")
p = session()
ask(p, "pkg take", B)
ask(p, "pkg set", ["PD7=low"] + B)
p.kill()  # this script's own child, by its handle
p.wait()
rec = os.path.join(tempfile.gettempdir(), f"dory-hold-{probe}.json")
print("record on file:", os.path.exists(rec))
one(["why"])
p = session()  # its facts say a hold was left
p.stdin.close()
p.wait(timeout=20)
one(["pkg", "release"])
one(["why"])
print("record on file after:", os.path.exists(rec))
