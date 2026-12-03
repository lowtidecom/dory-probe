#!/usr/bin/env python3
"""The Dory page's server (dulse-design docs/148 W1, docs/152): the page in page/ and the wasm from the crate.

  python web/serve.py           build, take the F429 bench lock, serve, open the page in Chrome. Click
                                Connect once and pick the Dory. Ctrl+C stops the server and gives the lock back.
  python web/serve.py --check   W1's check on the bench: under the lock, the native `dory` runs info, pads, scan
                                and doctor, then the page's session runs the same in Chrome (the grant from an
                                earlier Connect), and each command's lines are compared. Exit 1 if any differ.
  python web/serve.py --test    no hardware: headless Chrome. docs/152 §152.6's W3 check: the §152.1 command
                                table through the page's session on the lib's fake benches, line for line
                                against the native dory on the same fake (plus `bs sample --bsdl` on bs-t8,
                                `profile` on f4, a file written and downloaded); a session keeping its clock and
                                halt; a watch's first event before its answer; a Stop within 100 ms; then the
                                fake WebUSB Dory (page/fake-usb.js) in each mode. Exit 1 on a fail.

  python serve.py --bench w4    docs/152 W4's check on the F429: the memory view's bytes for RAM and flash ranges
                                against native `dory read` before and after, then its live mode on RAM that the
                                running image changes. In Chrome with the grant from an earlier Connect.

Options: --port N (8796), --no-build, --no-open, --serial S (the F429's Dory by default), --chrome PATH,
--no-lock (serve without taking the F429's lock: for the fake benches, or the page on a `dory serve --ws` that
holds its own probe).
"""
import datetime
import http.server
import json
import os
import re
import shutil
import signal
import socketserver
import subprocess
import sys
import tempfile
import threading
import time
import urllib.parse
from pathlib import Path

HERE = Path(__file__).resolve().parent
PAGE = HERE / "page"
WASM = HERE / "target" / "wasm32-unknown-unknown" / "release" / "dory_web.wasm"
HOST = HERE.parent / "host"
DORY = HOST / "target" / "release" / ("dory.exe" if os.name == "nt" else "dory")
OUT = HERE.parent / "out"
LOCK = Path("C:/h/locks/nucleo-f429.lock")
F429_DORY = "D63AAE3CF3F431C4"
TESTDATA = HOST / "tests" / "data"
TYPES = {".html": "text/html", ".js": "text/javascript", ".css": "text/css", ".wasm": "application/wasm", ".json": "application/json"}
# W1's commands: read only (docs/148 Q7: no flash and no RAM writes from the page in the first round)
W1 = ["info", "pads", "scan", "doctor"]

reports = []
report_ready = threading.Condition()
# the test plans the page asks for (/plan/ID): page/test.js
PLANS = {}


def inside(root, name):
    """root/name, or a path that isn't there if name climbs out of root (or names a dot file)"""
    p = (root / name).resolve()
    if root.resolve() not in p.parents or any(part.startswith(".") for part in Path(name).parts):
        return root / ".refused"
    return p


def arg(name, default=None):
    if name in sys.argv:
        return sys.argv[sys.argv.index(name) + 1]
    return default


class Handler(http.server.BaseHTTPRequestHandler):
    def log_message(self, fmt, *a):
        if "--verbose" in sys.argv:
            sys.stderr.write("http: " + fmt % a + "\n")

    def send_file(self, path):
        try:
            body = path.read_bytes()
        except OSError:
            self.send_error(404)
            return
        self.send_response(200)
        self.send_header("Content-Type", TYPES.get(path.suffix, "application/octet-stream"))
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        name = urllib.parse.unquote(self.path.split("?")[0]).lstrip("/") or "index.html"
        if name == "dory_web.wasm":
            self.send_file(WASM)
        elif name.startswith("plan/"):
            plan = PLANS.get(name[5:])
            if plan is None:
                self.send_error(404)
                return
            body = json.dumps(plan).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
        elif name.startswith("testdata/"):
            self.send_file(inside(TESTDATA, name[9:]))
        else:
            self.send_file(inside(PAGE, name))

    def do_POST(self):
        if self.path != "/report":
            self.send_error(404)
            return
        n = int(self.headers.get("Content-Length", 0))
        r = json.loads(self.rfile.read(n))
        self.send_response(204)
        self.end_headers()
        with report_ready:
            reports.append(r)
            report_ready.notify_all()


class Server(socketserver.ThreadingMixIn, http.server.HTTPServer):
    daemon_threads = True


def build():
    for what, cwd, cmd in [("wasm", HERE, ["cargo", "build", "--release", "--target", "wasm32-unknown-unknown"]),
                           ("native dory", HOST, ["cargo", "build", "--release", "--bin", "dory"])]:
        if subprocess.run(cmd, cwd=cwd).returncode != 0:
            sys.exit(f"FAIL: {what} build")


def chrome_path():
    p = arg("--chrome")
    if p:
        return p
    for c in [os.path.expandvars(r"%ProgramFiles%\Google\Chrome\Application\chrome.exe"),
              os.path.expandvars(r"%ProgramFiles(x86)%\Google\Chrome\Application\chrome.exe"),
              os.path.expandvars(r"%LocalAppData%\Google\Chrome\Application\chrome.exe"),
              shutil.which("google-chrome") or "", shutil.which("google-chrome-stable") or "",
              shutil.which("chromium") or "", shutil.which("chromium-browser") or ""]:
        if c and Path(c).exists():
            return c
    sys.exit("FAIL: no Chrome found (--chrome PATH)")


def wait_report(timeout, run=None):
    """The next report (with `run`: the next one from that run, others dropped and said)"""
    with report_ready:
        end = time.time() + timeout
        while True:
            while reports:
                r = reports.pop(0)
                if run is None or r.get("run") == run:
                    return r
                print(f"     (a report from run {r.get('run')!r} came during run {run!r}; dropped)")
            left = end - time.time()
            if left <= 0:
                return None
            report_ready.wait(left)


def native(argv, cwd=None):
    """`dory ARGV`: its exit code, stdout lines, stderr lines"""
    p = subprocess.run([str(DORY), *argv], capture_output=True, text=True, encoding="utf-8", errors="replace", cwd=cwd)
    return p.returncode, p.stdout.splitlines(), p.stderr.splitlines()


def page_lines(r):
    """A page result's exit code, stdout lines, stderr lines (lines with newlines in them split, as a terminal shows)"""
    out = [l for e, line in r["out"] if not e for l in line.split("\n")]
    err = [l for e, line in r["out"] if e for l in line.split("\n")]
    return r["code"], out, err


# a time the host measured (read's "in 0.017 s (4 KB/s", check's "findings (0.07 s)"): not the same twice, natively
# either
MEASURED = re.compile(r"in \d+\.\d+ s \(\d+ KB/s|\(\d+\.\d+ s\)")


def compare(argv, nat, pg):
    """What differs between the native run and the page's, as lines to print (empty: the same). A time the host
    measured is left out of the comparison (MEASURED)."""
    nat = (nat[0], [MEASURED.sub("(time)", l) for l in nat[1]], [MEASURED.sub("(time)", l) for l in nat[2]])
    pg = (pg[0], [MEASURED.sub("(time)", l) for l in pg[1]], [MEASURED.sub("(time)", l) for l in pg[2]])
    diffs = []
    for what, a, b in (("exit code", [nat[0]], [pg[0]]), ("stdout", nat[1], pg[1]), ("stderr", nat[2], pg[2])):
        if a == b:
            continue
        diffs.append(f"{' '.join(argv)}: {what} differs")
        for i in range(max(len(a), len(b))):
            x = a[i] if i < len(a) else "(none)"
            y = b[i] if i < len(b) else "(none)"
            if x != y:
                diffs.append(f"  line {i + 1}: native {x!r}")
                diffs.append(f"  {'':{len(str(i + 1)) + 6}}page   {y!r}")
    return diffs


class Chrome:
    """A headless Chrome on a throwaway profile, killed by its own PID and children (never by name)"""

    def __init__(self, url):
        self.prof = tempfile.mkdtemp(prefix="dory-page-test-")
        args = [chrome_path(), "--headless=new", f"--user-data-dir={self.prof}", "--no-first-run",
                "--no-default-browser-check", "--disable-extensions"]
        if os.name != "nt":
            # GitHub's ubuntu runners don't allow Chrome's user-namespace sandbox
            args.append("--no-sandbox")
        self.p = subprocess.Popen(args + [url], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                                  start_new_session=os.name != "nt")

    def close(self):
        if os.name == "nt":
            subprocess.run(["taskkill", "/PID", str(self.p.pid), "/T", "/F"], capture_output=True)
        else:
            try:
                os.killpg(self.p.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
        self.p.wait()
        shutil.rmtree(self.prof, ignore_errors=True)


def run_plan(port, steps, timeout=300, url_q=None, open_chrome=None):
    """The page runs `steps` (page/test.js) in a headless Chrome; its report, or None"""
    run = f"t{os.getpid()}-{len(PLANS)}"
    PLANS[run] = {"steps": steps}
    url = f"http://localhost:{port}/?{urllib.parse.urlencode({'test': run, **(url_q or {})})}"
    if open_chrome:
        open_chrome(url)
        return wait_report(timeout, run)
    c = Chrome(url)
    try:
        return wait_report(timeout, run)
    finally:
        c.close()


# docs/152 §152.1's table, by bench: the commands the page runs through its session, each against native
F4 = ["info", "pads", "scan", "doctor", "check", "halt", "regs", "why", "go", "peek 0x20000000", "read 0x20000000 64",
      "rom", "faults", "bp 0x08000100", "wp 0x20000000", "watch 0x20000000 --seconds 0.5", "lock status",
      "uart selftest", "profile"]
E200 = ["e200 id", "e200 status", "e200 halt", "e200 regs", "e200 faults", "e200 peek 0x40000000", "e200 go", "e200 clocks"]
BS = ["bs sample --bsdl dory_t8.bsd"]


def table_steps():
    steps = []
    for bench, cmds, files in (("f4", F4, []), ("e200", E200, []), ("bs-t8", BS, ["dory_t8.bsd"])):
        for c in cmds:
            w = c.split()
            # the command's own words, then its arguments (session.js splits a typed line the same way)
            n = 2 if w[0] in ("e200", "lock", "uart", "bs") else 1
            steps.append({"name": f"{bench}: {c}", "kind": "lines", "bench": bench, "command": " ".join(w[:n]), "words": w[n:], "files": files})
    steps.append({"name": "f4: read --out", "kind": "lines", "bench": "f4", "command": "read", "words": ["0x08000000", "256", "--out", "flash.bin"]})
    return steps


# --test: the page's session against the native dory on the lib's fake benches, then the fake WebUSB Dory
def run_tests(port):
    fails = 0
    checks = 0

    def result(name, problems, detail=""):
        nonlocal fails, checks
        checks += 1
        fails += bool(problems)
        print(f"{'FAIL' if problems else 'ok  '} {name:34} {detail}")
        for m in problems:
            print(f"     {m}")

    s = "FAKE0123456789AB"
    steps = table_steps()
    steps += [
        {"name": "session keeps", "kind": "seq", "bench": "f4", "commands": [{"command": "halt"}, {"command": "why"}, {"command": "regs"}]},
        {"name": "live watch", "kind": "live", "bench": "f4-live", "command": "watch", "words": ["0x20000000", "--seconds", "2"]},
        {"name": "cancel watch", "kind": "cancel", "bench": "f4-live", "command": "watch", "words": ["0x20000000", "--seconds", "10"], "after_ms": 300},
        {"name": "memory view", "kind": "w4", "bench": "f4-live", "ranges": [[0x20000000, 64], [0x08000000, 128]], "live_s": 0.6},
    ]
    usb = [
        ("good", ["info", "scan --swd-only"], None),
        ("stale", ["info", "scan --swd-only"], "same"),
        ("emptyinfo", ["scan --swd-only"], "descriptor"),
        ("bad", ["scan --swd-only"], "malformed"),
        ("nodory", ["info"], "no dory interface"),
        ("locked", ["pads"], "the probe's lock refused dory op 0x03"),
        ("none", [], "hasn't been granted"),
    ]
    for mode, cmds, _ in usb:
        steps.append({"name": f"usb {mode}", "kind": "usb", "mode": mode, "serial": s,
                      "commands": [{"command": c.split()[0], "words": c.split()[1:]} for c in cmds]})
    r = run_plan(port, steps)
    if r is None:
        print("FAIL no report from the page within 300 s")
        return 1
    browser = r["env"]["browser"]
    if not r["env"]["jspi"]:
        result("JSPI", ["no JSPI in this Chrome"])
    res = {x["name"]: x for x in r["results"]}

    # 1. the table: each command's lines, the page's session against native on the same fake
    with tempfile.TemporaryDirectory(prefix="dory-native-") as tmp:
        for st in table_steps():
            x = res.get(st["name"], {})
            if "out" not in x:
                result(st["name"], [f"no result: {x.get('error') or x.get('open')}"])
                continue
            argv = [*st["command"].split(), *st["words"], "--fake", st["bench"]]
            nat = native(argv, cwd=TESTDATA if st.get("files") else tmp)
            pg = page_lines(x)
            d = compare(argv, nat, pg)
            if "--out" in st["words"]:
                f = st["words"][st["words"].index("--out") + 1]
                want = (Path(tmp) / f).read_bytes().hex()
                got = [w for w in x.get("written", []) if w["name"] == f]
                if not got or got[0]["hex"] != want:
                    d.append(f"{f}: the page's download isn't native's file ({len(want) // 2} bytes)")
            result(st["name"], d, f"{len(pg[1]) + len(pg[2])} lines the same, exit {pg[0]}, page {x['ms']} ms")

    # 2. a session keeps the clock and the halt between requests (docs/152 Q2)
    x = res.get("session keeps", {})
    p = []
    if "results" not in x:
        p.append(f"no result: {x}")
    else:
        if [y["code"] for y in x["results"]] != [0, 0, 0]:
            p.append(f"exit codes {[y['code'] for y in x['results']]}")
        why = " ".join(l for _, l in x["results"][1]["out"])
        if "halted" not in why:
            p.append(f"why after halt: {why!r}")
        if x["facts"].get("clock_checks") != 1:
            p.append(f"clock checks {x['facts'].get('clock_checks')} in three requests, want 1")
    result("session keeps clock + halt", p, f"clock checks {x.get('facts', {}).get('clock_checks')}")

    # 3. events as they happen: a 2 s watch's first sample long before its answer
    x = res.get("live watch", {})
    p = []
    if x.get("first_event_ms") is None:
        p.append(f"no event: {x}")
    elif not x["first_event_ms"] < x["answer_ms"] - 1000:
        p.append(f"first event at {x['first_event_ms']:.0f} ms, answer at {x['answer_ms']:.0f} ms")
    result("watch: first event before end", p, f"first event {x.get('first_event_ms') or 0:.0f} ms, answer {x.get('answer_ms', 0):.0f} ms")

    # 4. Stop: a 10 s watch stopped 300 ms after its first event ends within 100 ms
    x = res.get("cancel watch", {})
    p = []
    if x.get("stop_ms") is None:
        p.append(f"never stopped: {x}")
    else:
        if x["stop_ms"] > 100:
            p.append(f"stopped {x['stop_ms']:.0f} ms after Stop, want 100 at most")
        if not x.get("ok"):
            p.append(f"the stopped watch didn't answer ok: {x}")
    result("cancel: watch stops in 100 ms", p, f"stop took {x.get('stop_ms') or 0:.0f} ms, answer at {x.get('answer_ms', 0):.0f} ms")

    # 5. the memory view (W4) on the fake: its bytes as native `dory read`, and live mode starts and stops cleanly
    x = res.get("memory view", {})
    p = []
    for rd in x.get("reads", []):
        n = len(rd["hex"] or "") // 2
        nat = native(["read", hex(rd["addr"]), str(n or 1), "--fake", "f4"])
        want = "".join(l.split(":", 1)[1].replace(" ", "") for l in nat[1] if ":" in l)
        if not rd["hex"] or rd["hex"] != want:
            p.append(f"{hex(rd['addr'])}: page {rd['hex']!r} native {want!r} ({rd['status']})")
    if not x.get("live") or "live" not in x["live"][-1]["status"]:
        p.append(f"live mode: {x.get('live') or x}")
    result("memory view as dory read", p, f"{len(x.get('reads', []))} ranges")

    # 6. the fake WebUSB Dory: the bridge, the sync, the interfaces (the native dory can't reach this fake, so the
    # lines are written here)
    good = None
    for mode, cmds, check in usb:
        x = res.get(f"usb {mode}", {})
        o = x.get("open", {})
        lines = [page_lines(y) for y in x.get("results", [])]
        problems = []
        first = lambda k: (lines[k][1] or lines[k][2] or [""])[0]
        if check == "hasn't been granted":
            if "error" not in o or check not in o["error"].lower():
                problems.append(f"want the session refused with {check!r}: {o}")
        elif "error" in o:
            problems.append(f"session: {o['error']}")
        elif mode == "good":
            good = lines
            if lines[0][0] != 0 or not first(0).startswith("Dory engine v2: script up to 1024 bytes, 4 slots, 4096 byte response buffer"):
                problems.append(f"info: exit {lines[0][0]}, {first(0)!r}")
            want = f"probe Dory CMSIS-DAP (fake) ({s}), firmware 2.3.1-fake, wires: swd jtag"
            if first(1) != want:
                problems.append(f"scan: first line {first(1)!r}, want {want!r}")
        elif check == "same":
            if lines != good:
                problems.append(f"differs from good (two stale answers should be dropped): {lines} against {good}")
        elif check == "descriptor":
            want = f"probe Dory CMSIS-DAP (fake) ({s}), firmware d.03 (USB bcdDevice), wires: swd jtag"
            if first(0) != want:
                problems.append(f"scan: first line {first(0)!r}, want {want!r}")
        else:
            text = " ".join(lines[0][2]).lower()
            if lines[0][0] == 0 or check not in text:
                problems.append(f"want a failure with {check!r}: exit {lines[0][0]}, {lines[0][1] + lines[0][2]}")
            if mode == "locked" and o.get("level") != "debug":
                problems.append(f"the session's level {o.get('level')!r}, want debug (the fake's lock)")
        result(f"fake WebUSB {mode}", problems, "; ".join(f"exit {y[0]}" for y in lines) or o.get("error", "")[:60])
    print(f"{checks - fails} of {checks} checks pass ({browser})")
    return 1 if fails else 0


def take_lock():
    stamp = f"dory-w1-page web/serve.py pid {os.getpid()} {datetime.datetime.now():%Y-%m-%d %H:%M}\n"
    try:
        fd = os.open(LOCK, os.O_CREAT | os.O_EXCL | os.O_WRONLY)
    except FileExistsError:
        held = LOCK.read_text(errors="replace").strip()
        sys.exit(f"FAIL: {LOCK} is held ({held}); nothing opened, the lock left as it is")
    os.write(fd, stamp.encode())
    os.close(fd)
    return stamp


def give_lock(stamp):
    try:
        if LOCK.read_text() == stamp:
            LOCK.unlink()
    except OSError:
        pass


def check(port, serial):
    """W1's check: native, then the page's session, on the probe; under the lock (taken by the caller)"""
    nat = {}
    for c in W1:
        argv = [*c.split(), "--probe", serial]
        print(f"native: dory {' '.join(argv)}")
        nat[c] = native(argv)
    steps = [{"name": "bench", "kind": "real", "serial": serial, "commands": [{"command": c, "words": []} for c in W1]}]
    print("page: the grant from an earlier Connect runs it on load (if not: open the page, click Connect, pick the Dory)")
    opener = None if "--no-open" in sys.argv else (lambda url: subprocess.Popen([chrome_path(), url]))
    r = run_plan(port, steps, timeout=900, open_chrome=opener)
    if r is None:
        print("FAIL: no report from the page within 15 minutes")
        return 1, None
    OUT.mkdir(exist_ok=True)
    f = OUT / f"webusb-w1-{datetime.datetime.now():%Y%m%d-%H%M%S}.json"
    f.write_text(json.dumps({"native": {c: {"code": v[0], "stdout": v[1], "stderr": v[2]} for c, v in nat.items()}, "page": r}, indent=2))
    x = r["results"][0]
    print(f"browser: {r['env']['browser']}; session: {x.get('open')}")
    if "error" in x.get("open", {}):
        return 1, f
    bad = 0
    for c, res in zip(W1, x["results"]):
        argv = [*c.split(), "--probe", serial]
        pg = page_lines(res)
        d = compare(argv, nat[c], pg)
        bad += bool(d)
        print(f"{'DIFFERS' if d else 'same   '} dory {c:7} exit {pg[0]}, {len(pg[1])} lines, page {res['ms']} ms")
        for m in d:
            print(f"     {m}")
    print(f"{len(W1) - bad} of {len(W1)} commands give the same lines (saved {f})")
    return (1 if bad else 0), f


def bench_w4(port, serial):
    """W4's check: the memory view against `dory read`, and live mode showing a counter move"""
    ranges = [(0x20000000, 256), (0x08000000, 256)]
    OUT.mkdir(exist_ok=True)
    before = {a: native(["read", hex(a), str(n), "--out", str(OUT / f"w4-{a:08x}-a.bin"), "--probe", serial]) for a, n in ranges}
    steps = [{"name": "w4", "kind": "w4", "serial": serial, "ranges": [list(r) for r in ranges], "live_s": 3, "registers": "RCC", "core": True}]
    opener = None if "--no-open" in sys.argv else (lambda url: subprocess.Popen([chrome_path(), url]))
    print("page: the memory view in Chrome (the grant from an earlier Connect)")
    r = run_plan(port, steps, timeout=300, open_chrome=opener)
    if r is None:
        print("FAIL: no report from the page")
        return 1
    after = {a: native(["read", hex(a), str(n), "--out", str(OUT / f"w4-{a:08x}-b.bin"), "--probe", serial]) for a, n in ranges}
    x = r["results"][0]
    f = OUT / f"w4-{datetime.datetime.now():%Y%m%d-%H%M%S}.json"
    f.write_text(json.dumps(r, indent=2))
    if "open" in x:
        print(f"FAIL: session: {x['open']}")
        return 1
    bad = 0
    for (a, n), rd in zip(ranges, x["reads"]):
        nb = (OUT / f"w4-{a:08x}-a.bin").read_bytes()
        na = (OUT / f"w4-{a:08x}-b.bin").read_bytes()
        pg = bytes.fromhex(rd["hex"] or "")
        moving = [i for i in range(0, n, 4) if nb[i:i + 4] != na[i:i + 4]]
        diff = [i for i in range(0, n, 4) if i not in moving and pg[i:i + 4] != nb[i:i + 4]]
        bad += bool(diff) or len(pg) != n
        print(f"{'FAIL' if diff or len(pg) != n else 'ok  '} memory view {hex(a)} {n} bytes: {n // 4 - len(diff)} of {n // 4} words as dory read"
              f" ({len(moving)} moving between the two native reads, not compared: {[hex(a + i) for i in moving]})")
        for i in diff[:8]:
            print(f"     {hex(a + i)}: page {pg[i:i + 4].hex()} native {nb[i:i + 4].hex()}")
    changed = max((s_["changed"] for s_ in x["live"]), default=0)
    print(f"{'ok  ' if changed else 'FAIL'} live mode: up to {changed} changed byte(s) flagged at once; last status: {x['live'][-1]['status'] if x['live'] else ''}")
    bad += not changed
    # the registers view's RCC against native peeks of the same registers
    rv = x.get("registers") or {}
    regs = [g for g in rv.get("regs", []) if g["value"] is not None]
    rbad = []
    for g in regs[:12]:
        nat = native(["peek", hex(g["addr"]), "--probe", serial])
        want = next((l.split(":")[-1].strip() for l in nat[1] if l.startswith("0x")), None)
        if want is None or int(want, 16) != g["value"]:
            rbad.append(f"{g['name']} {hex(g['addr'])}: view {g['value']:#010x} native {nat[1] + nat[2]}")
    print(f"{'FAIL' if rbad or not regs else 'ok  '} registers view {rv.get('svd')} RCC: {len(regs[:12]) - len(rbad)} of {len(regs[:12])} registers as dory peek ({rv.get('status', rv.get('error'))})")
    for m in rbad:
        print(f"     {m}")
    bad += bool(rbad) or not regs
    c = x.get("core") or {}
    print(f"{'ok  ' if c.get('regs') else 'FAIL'} core view: {c.get('why')}; faults {c.get('faults')}; code {c.get('code')}")
    bad += not c.get("regs")
    print(f"saved {f}")
    return 1 if bad else 0


def main():
    port = int(arg("--port", "8796"))
    serial = arg("--serial", F429_DORY)
    if "--no-build" not in sys.argv:
        build()
    for f in (WASM, DORY):
        if not f.exists():
            sys.exit(f"FAIL: no {f}")
    srv = Server(("127.0.0.1", port), Handler)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    if "--test" in sys.argv:
        code = run_tests(port)
        srv.shutdown()
        sys.exit(code)
    stamp = None if "--no-lock" in sys.argv else take_lock()
    try:
        if "--check" in sys.argv:
            code, _ = check(port, serial)
            sys.exit(code)
        if arg("--bench") == "w4":
            sys.exit(bench_w4(port, serial))
        url = f"http://localhost:{port}/?serial={serial}"
        print(f"serving {url}  ({f'lock {LOCK} taken; Ctrl+C gives it back' if stamp else 'no lock taken: --no-lock'})")
        print("In Chrome: click Connect, pick the Dory, then a command. After the first time the page connects on load.")
        if "--no-open" not in sys.argv:
            subprocess.Popen([chrome_path(), url])
        while True:
            time.sleep(3600)
    except KeyboardInterrupt:
        pass
    finally:
        srv.shutdown()
        if stamp:
            give_lock(stamp)


if __name__ == "__main__":
    main()
