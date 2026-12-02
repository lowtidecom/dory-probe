#!/usr/bin/env python3
"""g7100.py PHASE [CSW...]: session E, G7100 on the F407 custom board. Phases:
  factory   take the lock, put factory sector 0 back, check it halted, pin reset to run it
  reads     (lock held) read 64 KB running, 3x per CSW given (hex), count wrong words
  restore   blink back, lock released
Log appends to g7100-run.txt next to this script."""
import os, struct, subprocess, sys, time
HERE = os.path.dirname(os.path.abspath(__file__))
FACT = "C:/dev/dulselang/dulse-bench/results/f407-custom-2026-12/factory/flash.bin"
BLINK = "C:/dev/dulselang/dulse-bench/results/f407-errata-2026-12/probe/blink.bin"
DORY = os.environ.get("DORY", "C:/dwt/dory-g7100-q2/host/target/release/dory.exe")
PROBE = "D862B9E03D302176"; WORK = "C:/h/f407/g7100"; LOCK = "C:/h/locks/stm32f407-custom.lock"
ME = "session E g7100.py (Dory read fix)"
N = 65536
os.makedirs(WORK, exist_ok=True)
ref = open(FACT, "rb").read()[:N]

def log(s):
    print(s, flush=True)
    with open(os.path.join(HERE, "g7100-run.txt"), "a") as f: f.write(s + "\n")

def dory(*a, env=None, check=True):
    e = dict(os.environ); e.update(env or {})
    r = subprocess.run([DORY, *a, "--probe", PROBE], cwd=WORK, capture_output=True, text=True, errors="replace", timeout=300, env=e)
    with open(os.path.join(WORK, "dory.log"), "a") as f: f.write(f"$ {env or ''} dory {' '.join(a)} (rc {r.returncode})\n{r.stdout}{r.stderr}\n")
    if check and r.returncode: raise RuntimeError(f"dory {' '.join(a)} rc {r.returncode}: {(r.stdout + r.stderr)[-300:]}")
    return r.stdout + r.stderr

def dory_read(addr, n, name, env=None, khz="4000"):
    p = os.path.join(WORK, name)
    if os.path.exists(p): os.remove(p)
    dory("read", hex(addr), str(n), "--out", name, "--khz", khz, *([ "--parts", os.environ["PARTS"]] if os.environ.get("PARTS") else []), env=env)
    return open(p, "rb").read()

def compare(b):
    wrong = w0 = 0; ex = []
    for o in range(0, N, 4):
        e = struct.unpack_from("<I", ref, o)[0]; g = struct.unpack_from("<I", b, o)[0]
        if e != g:
            wrong += 1; w0 += bool(o & 15) and g == struct.unpack_from("<I", ref, o & ~15)[0]
            if len(ex) < 3: ex.append(f"{0x08000000 + o:#x}:{g:#010x}/{e:#010x}")
    return wrong, w0, ex

def mylock():
    return os.path.exists(LOCK) and open(LOCK).read().startswith(ME)

phase = sys.argv[1] if len(sys.argv) > 1 else ""
log(f"== {phase} {' '.join(sys.argv[2:])} {time.strftime('%FT%T%z')} dory {DORY}")
if phase == "factory":
    try: fd = os.open(LOCK, os.O_CREAT | os.O_EXCL | os.O_WRONLY)
    except FileExistsError: sys.exit("LOCK HELD: " + open(LOCK).read())
    os.write(fd, f"{ME} {time.strftime('%FT%T%z')}\n".encode()); os.close(fd)
    s0 = open(FACT, "rb").read()[:16384]
    open(os.path.join(WORK, "factory-s0.bin"), "wb").write(s0)
    dory("reset", "--halt", "--pin"); dory("flash-f4", "factory-s0.bin", "0x08000000"); dory("reset", "--halt", "--pin")
    if dory_read(0x08000000, 16384, "rb.bin") != s0: sys.exit("READBACK DIFFERS (lock kept; run restore)")
    log("factory sector 0 back, read back halted OK")
    dory("reset", "--pin"); time.sleep(3)
    log("running factory firmware")
elif phase == "reads":
    if not mylock(): sys.exit("not my lock")
    rounds = int(os.environ.get("ROUNDS", "3"))
    for k in range(rounds):
        for csw in sys.argv[2:]:
            w, z, ex = compare(dory_read(0x08000000, N, "r.bin", env={"DORY_EXP_CSW": csw}))
            log(f"R{k} csw {csw}: wrong {w} w0 {z} {' '.join(ex)}")
elif phase == "watch":  # g7100.py watch [noparts]: 8 flash words at line offsets 4/8/12, read every 1 ms for 3 s
    if not mylock(): sys.exit("not my lock")
    import json, re
    addrs = [0x08000b98, 0x08000c0c, 0x080021b8, 0x08002578, 0x08001098, 0x080016bc, 0x08002508, 0x08002594]
    extra = ["--parts", os.environ["PARTS"]] if os.environ.get("PARTS") else []
    for k in range(int(os.environ.get("ROUNDS", "3"))):
        out = dory("watch", *[hex(a) for a in addrs], "--seconds", "3", "--every-us", "1000", "--json", *extra)
        j = json.loads(out[out.index("{"):])
        wrong = sum(1 for c in j["result"]["changes"] for a, v in zip(addrs, c.get("values", [])) if int(v, 16) != struct.unpack_from("<I", ref, a - 0x08000000)[0])
        w0 = sum(1 for c in j["result"]["changes"] for a, v in zip(addrs, c.get("values", [])) if int(v, 16) == struct.unpack_from("<I", ref, (a & ~15) - 0x08000000)[0] and int(v, 16) != struct.unpack_from("<I", ref, a - 0x08000000)[0])
        log(f"W{k} {'parts ' + os.environ['PARTS'][-8:] if extra else 'built-in parts'}: {j['result'].get('reads')} reads, {len(j['result']['changes'])} change records, wrong values {wrong} (word 0 of line: {w0}), read_setup {j['result'].get('read_setup')}")
    log("DBGMCU_CR after: " + dory("peek", "0xE0042004").strip().splitlines()[-1])
elif phase == "break":  # a 30 s watch, CTRL_BREAK after 3 s: it must stop at once, rc 0, DBGMCU_CR back
    if not mylock(): sys.exit("not my lock")
    import signal
    t = time.time()
    p = subprocess.Popen([DORY, "watch", "0x08000b98", "--seconds", "30", "--probe", PROBE], cwd=WORK, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, creationflags=subprocess.CREATE_NEW_PROCESS_GROUP)
    time.sleep(3)
    os.kill(p.pid, signal.CTRL_BREAK_EVENT)
    out, _ = p.communicate(timeout=40)
    log(f"break: rc {p.returncode} after {time.time() - t:.1f} s; last lines: {out.decode(errors='replace').strip().splitlines()[-2:]}")
    log("DBGMCU_CR after: " + dory("peek", "0xE0042004").strip().splitlines()[-1])
elif phase == "restore":
    if not mylock(): sys.exit("not my lock")
    blink = open(BLINK, "rb").read()
    open(os.path.join(WORK, "blink.bin"), "wb").write(blink)
    dory("reset", "--halt", "--pin"); dory("flash-f4", "blink.bin", "0x08000000"); dory("reset", "--halt", "--pin")
    if dory_read(0x08000000, len(blink), "rb2.bin") != blink: sys.exit("BLINK READBACK DIFFERS (lock kept)")
    dory("reset", "--pin"); os.remove(LOCK); log("blink restored, lock released")
else:
    sys.exit("usage: g7100.py factory|reads CSW..|restore")
