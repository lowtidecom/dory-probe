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

  python serve.py --bench w6    docs/152 W6's check on the F429: doctor and pins find through the page against
                                native, line for line, and the wiring view's drawing of both.
  python serve.py --bench w4    docs/152 W4's check on the F429: the memory view's bytes for RAM and flash ranges
                                against native `dory read` before and after, then its live mode on RAM that the
                                running image changes. In Chrome with the grant from an earlier Connect.

  python serve.py --bench w5    docs/152 W5's check on the F429: the whole flash backed up natively, a 32 KB
                                pattern written at 0x08008000 from the flash view (plan, commit, verify), the
                                backup's same 32 KB written back from the view, then all of the flash read
                                natively and compared with the backup, and the board reset to run its image.

  --bench w4|w5 --ws PORT       the same over the WebSocket transport (W7): a native `dory serve --ws PORT` holds
                                the probe and the page runs headless (Chrome, or --browser PATH, Firefox say),
                                no WebUSB grant needed.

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
# each bench Dory's board lock (--serial picks the Dory, and so the lock)
LOCKS = {F429_DORY: LOCK, "D862B9E03D302176": Path("C:/h/locks/stm32f407-custom.lock")}
TESTDATA = HOST / "tests" / "data"
TYPES = {".html": "text/html", ".js": "text/javascript", ".css": "text/css", ".wasm": "application/wasm", ".json": "application/json"}
# W1's commands: read only (docs/148 Q7: no flash and no RAM writes from the page in the first round)
W1 = ["info", "pads", "scan", "doctor"]

reports = []
report_ready = threading.Condition()
# the test plans the page asks for (/plan/ID): page/test.js
PLANS = {}
# the step the page said it started last (/progress), for a page that never reports
LAST_STEP = [None]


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
        if self.path == "/progress":
            n = int(self.headers.get("Content-Length", 0))
            LAST_STEP[0] = json.loads(self.rfile.read(n)).get("step")
            self.send_response(204)
            self.end_headers()
            return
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
    # HTTPServer sets SO_REUSEADDR, which on Windows lets a second server bind a port the first one holds, and then
    # one of them gets the other's page requests (a --test run went to a --no-lock server on the same port)
    allow_reuse_address = False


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


def elf_text(e):
    """(file offset, 64, address) of 64 bytes into an ELF32's first executable PT_LOAD"""
    import struct
    phoff, = struct.unpack_from("<I", e, 28)
    phentsize, phnum = struct.unpack_from("<HH", e, 42)
    for i in range(phnum):
        typ, off, vaddr, paddr, filesz, memsz, flags = struct.unpack_from("<IIIIIII", e, phoff + i * phentsize)
        if typ == 1 and flags & 1 and filesz >= 64:
            return [off, 64, vaddr]
    return [0, 64, 0]


def test_images():
    """A 20 KB pattern as a .bin (at the flash's start) and the same pattern as Intel HEX at 0x08008000, base64"""
    import base64
    data = bytes((i * 7 + (i >> 8)) & 0xFF for i in range(20 * 1024))
    lines = [":020000040800F2"]
    for off in range(0, len(data), 16):
        a = 0x8000 + off
        chunk = data[off:off + 16]
        rec = bytes([len(chunk), a >> 8, a & 0xFF, 0]) + chunk
        lines.append(":" + (rec + bytes([(-sum(rec)) & 0xFF])).hex().upper())
    lines.append(":00000001FF")
    hexfile = "".join(line + "\n" for line in lines)
    return {"t.bin": base64.b64encode(data).decode(), "t.hex": base64.b64encode(hexfile.encode()).decode()}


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
        {"name": "flash view", "kind": "flash", "bench": "f4", "write": True, "option_bytes": True,
         "images": ["t.bin", "t.hex"], "files": test_images()},
        {"name": "flash view at inspect", "kind": "flash", "bench": "f4", "write": True, "max_level": "inspect",
         "images": ["t.bin"], "files": test_images()},
        {"name": "wiring view", "kind": "wiring", "bench": "f4", "find": "2,3,6,7",
         "commands": [{"command": "doctor"}, {"command": "pins find", "words": ["--pins", "2,3,6,7"]}]},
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
    # W7: the same through the WebSocket to a native `dory serve --ws` (the page loads no wasm for these)
    wsport = port + 1000
    for st in table_steps():
        if st["bench"] == "f4":
            steps.append({**st, "name": "ws " + st["name"], "ws": wsport})
    steps += [
        {"name": "ws session keeps", "kind": "seq", "bench": "f4", "ws": wsport, "commands": [{"command": "halt"}, {"command": "why"}, {"command": "regs"}]},
        {"name": "ws cancel watch", "kind": "cancel", "bench": "f4-live", "ws": wsport, "command": "watch", "words": ["0x20000000", "--seconds", "10"], "after_ms": 300},
        {"name": "ws memory view", "kind": "w4", "bench": "f4-live", "ws": wsport, "ranges": [[0x20000000, 64], [0x08000000, 128]], "live_s": 0.6},
        {"name": "ws flash view", "kind": "flash", "bench": "f4", "ws": wsport, "write": True, "option_bytes": True, "images": ["t.bin", "t.hex"], "files": test_images()},
    ]
    # dulse's module, when a dulse build has been copied into page/dulse (not in the repository, so CI skips this)
    dulse_elf = Path(arg("--dulse-elf", str(HERE.parent.parent / "d152-dulse-wasm" / "tests" / "images" / "access_idioms_f429.elf")))
    have_dulse = (PAGE / "dulse" / "dulsec.wasm").exists() and dulse_elf.exists()
    if have_dulse:
        import base64
        e = dulse_elf.read_bytes()
        steps.append({"name": "dulse", "kind": "dulse", "part": "stm32f42x", "elf": base64.b64encode(e).decode(), "window": elf_text(e)})
    nws = NativeWs(wsport)
    try:
        r = run_plan(port, steps)
    finally:
        nws.close()
    if r is None:
        print(f"FAIL no report from the page within 300 s (its last step: {LAST_STEP[0]})")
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

    # 1b. W7: the f4 table again through the native session over the WebSocket, against native, line for line
    with tempfile.TemporaryDirectory(prefix="dory-native-") as tmp:
        for st in table_steps():
            if st["bench"] != "f4":
                continue
            x = res.get("ws " + st["name"], {})
            if "out" not in x:
                result("ws " + st["name"], [f"no result: {x.get('error') or x.get('open')}"])
                continue
            argv = [*st["command"].split(), *st["words"], "--fake", st["bench"]]
            nat = native(argv, cwd=tmp)
            pg = page_lines(x)
            d = compare(argv, nat, pg)
            if "--out" in st["words"]:
                f = st["words"][st["words"].index("--out") + 1]
                got = [w for w in x.get("written", []) if w["name"] == f]
                if not got or got[0]["hex"] != (Path(tmp) / f).read_bytes().hex():
                    d.append(f"{f}: the download over the WebSocket isn't native's file")
            result("ws " + st["name"], d, f"{len(pg[1]) + len(pg[2])} lines the same, exit {pg[0]}, {x['ms']} ms")
    x = res.get("ws session keeps", {})
    p = [] if x.get("facts", {}).get("clock_checks") == 1 and "halted" in " ".join(l for _, l in x["results"][1]["out"]) else [f"{x}"[:300]]
    result("ws session keeps clock + halt", p)
    x = res.get("ws cancel watch", {})
    p = [] if x.get("stop_ms") is not None and x["stop_ms"] <= 100 and x.get("ok") else [f"{x}"[:300]]
    result("ws cancel: watch stops in 100 ms", p, f"stop took {x.get('stop_ms') or 0:.0f} ms")
    x = res.get("ws memory view", {})
    p = []
    for rd in x.get("reads", []):
        n = len(rd["hex"] or "") // 2
        nat = native(["read", hex(rd["addr"]), str(n or 1), "--fake", "f4"])
        want = "".join(l.split(":", 1)[1].replace(" ", "") for l in nat[1] if ":" in l)
        if not rd["hex"] or rd["hex"] != want:
            p.append(f"{hex(rd['addr'])}: page {rd['hex']!r} native {want!r} ({rd['status']})")
    if not x.get("reads"):
        p.append(f"{x}"[:300])
    result("ws memory view as dory read", p)
    x = res.get("ws flash view", {})
    p = []
    for name in ("t.bin", "t.hex"):
        y = x.get(name, {})
        if "nothing left to write" not in str((y.get("written") or {}).get("status")) or "is the image" not in str(y.get("verified")):
            p.append(f"{name}: {y}"[:300])
    if "RDP=170 (level 0)" not in (x.get("option_bytes") or ""):
        p.append(f"option bytes: {x.get('option_bytes')!r}"[:200])
    result("ws flash view: plan, write, verify", p)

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

    # 6. the flash view (W5): plan, write by the plan's hash, verify, the option bytes read only; at inspect, refused
    x = res.get("flash view", {})
    p = []
    for name, want_at in (("t.bin", "0x08000000"), ("t.hex", "0x08008000")):
        y = x.get(name, {})
        pl = (y.get("prepared") or {}).get("plan")
        if not pl or pl["addr"] != want_at or pl["bytes"] != 20 * 1024:
            p.append(f"{name}: plan {pl and {k: pl[k] for k in ('addr', 'bytes', 'hash')}} ({(y.get('prepared') or {}).get('status')}), want 20480 bytes at {want_at}")
            continue
        if "routine stm32f4.flm" not in (pl.get("routine_why") and "routine " + pl["routine_why"] or ""):
            p.append(f"{name}: routine_why {pl.get('routine_why')!r}")
        w = y.get("written") or {}
        if "nothing left to write" not in str(w.get("status", "")):
            p.append(f"{name}: write: {w.get('status')}")
        if "is the image" not in str(y.get("verified")):
            p.append(f"{name}: verify: {y.get('verified')}")
    ob = x.get("option_bytes") or ""
    if "RDP=170 (level 0)" not in ob:
        p.append(f"option bytes: {ob[:200]!r}")
    result("flash view: plan, write, verify", p, f"{', '.join(n for n in ('t.bin', 't.hex') if n in x)}; option bytes {'read' if 'RDP' in ob else 'missing'}")
    x = res.get("flash view at inspect", {}).get("t.bin", {})
    p = []
    if (x.get("allows") or {}).get("ok") is not False or "needs debug" not in (x.get("allows") or {}).get("why", ""):
        p.append(f"the Write button: {x.get('allows')}")
    if not x.get("refused") or x["refused"].get("kind") != "refused_by_level":
        p.append(f"the request: {x.get('refused')}")
    result("flash view at inspect: refused", p, (x.get("allows") or {}).get("why", ""))

    # 6c. dulse's module through the page's hook (when it's in the page)
    if have_dulse:
        x = res.get("dulse", {})
        c = x.get("check") or {}
        dl = x.get("disasm") or []
        p = []
        if c.get("code") not in (0, 1) or c.get("board") != "nucleo-f429zi":
            p.append(f"check: {x}"[:300])
        if not dl or not all(i.get("text") for i in dl):
            p.append(f"disasm: {dl}"[:300])
        result("dulse: check and disasm", p, f"{x.get('version', '')[:40]}; check exit {c.get('code')}, {c.get('findings')} finding(s); {dl[:1]}")

    # 6b. the wiring view (W6): doctor and pins find line for line, and drawn
    p, detail = wiring_check(res.get("wiring view", {}), ["--fake", "f4"])
    result("wiring view: doctor, pins find", p, detail)

    # 7. the fake WebUSB Dory: the bridge, the sync, the interfaces (the native dory can't reach this fake, so the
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


def take_lock(serial=F429_DORY):
    global LOCK
    LOCK = LOCKS.get(serial, LOCK)
    stamp = f"dory page web/serve.py (d152) pid {os.getpid()} {datetime.datetime.now():%Y-%m-%d %H:%M}\n"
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


class NativeWs:
    """`dory serve --ws PORT` as this script's own child, stopped by its own PID (never by name)"""

    def __init__(self, port, *extra):
        self.port = port
        self.p = subprocess.Popen([str(DORY), "serve", "--ws", str(port), *extra], stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        first = self.p.stdout.readline()
        if '"ws"' not in first:
            raise SystemExit(f"FAIL: dory serve --ws {port}: {first!r} {self.p.stderr.read() if self.p.poll() is not None else ''}")

    def close(self):
        if os.name == "nt":
            subprocess.run(["taskkill", "/PID", str(self.p.pid), "/T", "/F"], capture_output=True)
        else:
            self.p.kill()
        self.p.wait()


def page_runner(port, ws):
    """How a bench step's page is opened: over the WebSocket, headless Chrome (no grant needed) or the browser
    --browser names; over WebUSB, the user's Chrome with its grant"""
    if ws:
        return lambda url: headless_browser(url)
    return None if "--no-open" in sys.argv else (lambda url: subprocess.Popen([chrome_path(), url]))


_browsers = []


def headless_browser(url):
    b = arg("--browser")
    if b:
        prof = tempfile.mkdtemp(prefix="dory-page-ff-")
        p = subprocess.Popen([b, "--headless", "--profile", prof, "--no-remote", url], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        _browsers.append(("pid", p, prof))
    else:
        _browsers.append(("chrome", Chrome(url), None))


def close_browsers():
    while _browsers:
        kind, b, prof = _browsers.pop()
        if kind == "chrome":
            b.close()
        else:
            if os.name == "nt":
                subprocess.run(["taskkill", "/PID", str(b.pid), "/T", "/F"], capture_output=True)
            else:
                b.kill()
            b.wait()
            shutil.rmtree(prof, ignore_errors=True)


def bench_w4(port, serial):
    """W4's check: the memory view against `dory read`, and live mode showing a counter move"""
    ranges = [(0x20000000, 256), (0x08000000, 256)]
    OUT.mkdir(exist_ok=True)
    before = {a: native(["read", hex(a), str(n), "--out", str(OUT / f"w4-{a:08x}-a.bin"), "--probe", serial]) for a, n in ranges}
    ws = int(arg("--ws", "0"))
    steps = [{"name": "w4", "kind": "w4", "serial": serial, "ranges": [list(r) for r in ranges], "live_s": 3, "registers": "RCC", "core": True, "ws": ws or None}]
    nws = NativeWs(ws) if ws else None
    print(f"page: the memory view, {'over the WebSocket to a native dory serve --ws ' + str(ws) + ' in ' + (arg('--browser') or 'headless Chrome') if ws else 'in Chrome (the grant from an earlier Connect)'}")
    try:
        r = run_plan(port, steps, timeout=300, open_chrome=page_runner(port, ws))
    finally:
        close_browsers()
        if nws:
            nws.close()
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


def bench_w5(port, serial):
    """W5's check on one board: a pattern flashed from the page and verified, the board's own bytes put back from
    the page, then the whole flash compared natively with the backup taken first"""
    import base64
    OUT.mkdir(exist_ok=True)
    stamp = f"{datetime.datetime.now():%Y%m%d-%H%M%S}"
    size = int(arg("--flash-kb", "2048")) * 1024
    at = 0x08008000
    n = 32 * 1024
    backup = OUT / f"w5-{serial}-{stamp}-backup.bin"
    print(f"native: backing up {size // 1024} KB of flash to {backup}")
    c = native(["read", "0x08000000", str(size), "--out", str(backup), "--khz", "10000", "--probe", serial])
    if c[0] != 0 or not backup.exists() or backup.stat().st_size != size:
        print(f"FAIL: backup: {c}")
        return 1
    old = backup.read_bytes()[at - 0x08000000:at - 0x08000000 + n]
    pattern = bytes((i * 13 + 0x5A + (i >> 9)) & 0xFF for i in range(n))
    if pattern == old:
        pattern = bytes(b ^ 0xFF for b in pattern)
    files = {"w5-pattern.bin": base64.b64encode(pattern).decode(), "w5-restore.bin": base64.b64encode(old).decode()}
    ws = int(arg("--ws", "0"))
    steps = [{"name": "w5", "kind": "flash", "serial": serial, "write": True, "option_bytes": True, "at": hex(at),
              "images": ["w5-pattern.bin", "w5-restore.bin"], "files": files, "ws": ws or None}]
    nws = NativeWs(ws) if ws else None
    print(f"page: the flash view, {'over the WebSocket to a native dory serve --ws ' + str(ws) if ws else 'in Chrome (the grant from an earlier Connect)'}")
    try:
        r = run_plan(port, steps, timeout=600, open_chrome=page_runner(port, ws))
    finally:
        close_browsers()
        if nws:
            nws.close()
    after = OUT / f"w5-{serial}-{stamp}-after.bin"
    c2 = native(["read", "0x08000000", str(size), "--out", str(after), "--khz", "10000", "--probe", serial])
    same = after.exists() and after.read_bytes() == backup.read_bytes()
    rst = native(["reset", "--probe", serial])
    f = OUT / f"w5-{serial}-{stamp}.json"
    f.write_text(json.dumps(r, indent=2))
    bad = 0
    if r is None:
        print("FAIL: no report from the page")
        bad += 1
    else:
        x = r["results"][0]
        if "open" in x:
            print(f"FAIL: session: {x['open']}")
            bad += 1
        for name in ("w5-pattern.bin", "w5-restore.bin"):
            y = x.get(name, {})
            pl = (y.get("prepared") or {}).get("plan") or {}
            w = y.get("written") or {}
            okw = "nothing left to write" in str(w.get("status")) and "is the image" in str(y.get("verified"))
            bad += not okw
            print(f"{'ok  ' if okw else 'FAIL'} {name}: plan {pl.get('hash')} ({', '.join(s_['action'] for s_ in pl.get('sectors', []))}); {w.get('status')}; {y.get('verified')}")
            print(f"     {w.get('report')}")
            print(f"     routine {pl.get('routine_why')}")
        print(f"     option bytes: {(x.get('option_bytes') or '').splitlines()[:2]}")
    print(f"{'ok  ' if same else 'FAIL'} the whole flash read natively after: {'the same as the backup' if same else 'DIFFERS from the backup ' + str(backup)} ({c2[2][-1:] if c2[2] else ''})")
    bad += not same
    print(f"     reset: exit {rst[0]} {rst[1][-1:] + rst[2][-1:]}")
    print(f"saved {f}")
    return 1 if bad else 0


def wiring_check(x, serial_args, cwd=None, before=None):
    """The wiring step's lines against native (`before`: native runs made just before the page, by command, since
    doctor and pins find change what drives the pins), and its drawing; (problems, detail)"""
    p = []
    for cmd, y in (x.get("lines") or {}).items():
        argv = [*cmd.split(), *serial_args]
        nat = (before or {}).get(cmd) or native(argv, cwd=cwd)
        d = compare(argv, nat, page_lines(y))
        p += d
    if not x.get("lines"):
        p.append(f"no lines: {x}"[:300])
    dr = x.get("doctor") or {}
    if not dr.get("wires"):
        p.append(f"the wiring view drew no wires after doctor: {dr}"[:300])
    fd = x.get("find")
    if fd is not None and (not fd.get("wires") or fd.get("moved")):
        p.append(f"pins find in the view: {fd}"[:300])
    return p, f"doctor: {dr.get('wires')} wires; pins find: {fd and fd.get('wires')} wires, moved {fd and fd.get('moved')}"


def bench_w6(port, serial):
    """W6's check on the F429: doctor and pins find through the page (lines against native), and the wiring view"""
    ws = int(arg("--ws", "0"))
    steps = [{"name": "w6", "kind": "wiring", "serial": serial, "ws": ws or None, "find": "2,3,6,7",
              "commands": [{"command": "doctor"}, {"command": "pins find", "words": ["--pins", "2,3,6,7"]}]}]
    # native just before the page, in the page's order: doctor twice (the second is what the page's first should
    # see), then pins find
    d1 = native(["doctor", "--probe", serial])
    d2 = native(["doctor", "--probe", serial])
    pf = native(["pins", "find", "--pins", "2,3,6,7", "--probe", serial])
    d3 = native(["doctor", "--probe", serial])
    stable = compare(["doctor"], d1, d2)
    print(f"native doctor twice: {'the same' if not stable else 'DIFFERENT: ' + '; '.join(stable)}")
    print(f"native doctor after pins find: {'the same as before it' if not compare(['doctor'], d2, d3) else 'different from before it: ' + '; '.join(compare(['doctor'], d2, d3))}")
    nws = NativeWs(ws) if ws else None
    try:
        r = run_plan(port, steps, timeout=600, open_chrome=page_runner(port, ws))
    finally:
        close_browsers()
        if nws:
            nws.close()
    if r is None:
        print("FAIL: no report from the page")
        return 1
    x = r["results"][0]
    f = OUT / f"w6-{datetime.datetime.now():%Y%m%d-%H%M%S}.json"
    OUT.mkdir(exist_ok=True)
    f.write_text(json.dumps(r, indent=2))
    if "open" in x:
        print(f"FAIL: session: {x['open']}")
        return 1
    # the page's doctor follows a doctor (d3), as d2 follows d1: doctor alone doesn't leave GP7 (TDO) the same (G7264)
    p, detail = wiring_check(x, ["--probe", serial], before={"doctor": d2, "pins find --pins 2,3,6,7": pf})
    print(f"{'FAIL' if p else 'ok  '} doctor and pins find through the page, line for line, and the wiring view: {detail}")
    for m in p:
        print(f"     {m}")
    print(f"saved {f}")
    return 1 if p else 0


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
    stamp = None if "--no-lock" in sys.argv else take_lock(serial)
    try:
        if "--check" in sys.argv:
            code, _ = check(port, serial)
            sys.exit(code)
        if arg("--bench") == "w4":
            sys.exit(bench_w4(port, serial))
        if arg("--bench") == "w5":
            sys.exit(bench_w5(port, serial))
        if arg("--bench") == "w6":
            sys.exit(bench_w6(port, serial))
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
