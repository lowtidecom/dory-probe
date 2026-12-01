#!/usr/bin/env python3
"""The Dory page's server (dulse-design docs/148, step W1): the page in page/ and the wasm from the crate.

  python web/serve.py           build, take the F429 bench lock, serve, open the page in Chrome. Click
                                Connect once and pick the Dory, then the command buttons. Ctrl+C stops
                                the server and gives the lock back.
  python web/serve.py --check   W1's check on the bench: under the lock, the native `dory` runs info,
                                pads, scan and doctor, then the page runs the same in Chrome (the grant
                                from an earlier Connect, else click Connect), and each command's lines are
                                compared. Exit 1 if any differ.
  python web/serve.py --test    no hardware: headless Chrome. The lib's fake bench (--fake f4) through the
                                page against the native dory on the same fake, line for line; then the
                                fake WebUSB Dory (page/fake-usb.js) in each mode. Exit 1 on a fail.

Options: --port N (8796), --no-build, --no-open, --serial S (the F429's Dory by default), --chrome PATH.
"""
import datetime
import http.server
import json
import os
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
TYPES = {".html": "text/html", ".js": "text/javascript", ".wasm": "application/wasm", ".json": "application/json"}
# W1's commands: read only (docs/148 Q7: no flash and no RAM writes from the page in the first round)
W1 = ["info", "pads", "scan", "doctor"]

reports = []
report_ready = threading.Condition()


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
        name = self.path.split("?")[0].lstrip("/") or "index.html"
        if name == "dory_web.wasm":
            self.send_file(WASM)
        elif "/" in name or name.startswith("."):
            self.send_error(404)
        else:
            self.send_file(PAGE / name)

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


def native(argv):
    """`dory ARGV`: its exit code, stdout lines, stderr lines"""
    p = subprocess.run([str(DORY), *argv], capture_output=True, text=True, encoding="utf-8", errors="replace")
    return p.returncode, p.stdout.splitlines(), p.stderr.splitlines()


def page_lines(r):
    """A page result's exit code, stdout lines, stderr lines (lines with newlines in them split, as a terminal shows)"""
    out = [l for e, line in r["out"] if not e for l in line.split("\n")]
    err = [l for e, line in r["out"] if e for l in line.split("\n")]
    return r["code"], out, err


def compare(argv, nat, pg):
    """What differs between the native run and the page's, as lines to print (empty: the same)"""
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


def page_url(port, cmds, **q):
    q["cmds"] = ",".join(cmds)
    q["report"] = "1"
    return f"http://localhost:{port}/?{urllib.parse.urlencode(q)}"


def headless(port, name, cmds, timeout=120, **q):
    run = f"t{os.getpid()}-{name}"
    c = Chrome(page_url(port, cmds, run=run, **q))
    try:
        return wait_report(timeout, run)
    finally:
        c.close()


# --test: the page against the native dory on the lib's fake bench, then the fake WebUSB Dory
def run_tests(port):
    fails = 0
    browser = None

    def result(name, problems, detail=""):
        nonlocal fails
        fails += bool(problems)
        print(f"{'FAIL' if problems else 'ok  '} {name:24} {detail}")
        for m in problems:
            print(f"     {m}")

    # 1. --fake f4: every W1 command, native and page, the same lines
    r = headless(port, "bench", W1, bench="f4")
    if r is None:
        result("fake bench f4", ["no report from the page within 120 s"])
    else:
        browser = r["env"]["browser"]
        if not r["env"]["jspi"]:
            result("JSPI", ["no JSPI in this Chrome"])
        for res in r["results"]:
            argv = res["argv"]
            pg = page_lines(res)
            nat = native(argv)
            d = compare(argv, nat, pg)
            if nat[0] != 0 and not d:
                d = [f"native exit {nat[0]}: the fake bench should pass {' '.join(argv)}"]
            result(f"dory {' '.join(argv)}", d, f"{len(pg[1])} lines the same, page {res['ms']} ms")

    # 2. the fake WebUSB Dory: the bridge, the sync, the interfaces (the native dory can't reach this fake, so
    # the lines are written here)
    s = "FAKE0123456789AB"
    good = None
    for mode, cmds, check in [
        ("good", ["info", "scan --swd-only"], None),
        ("stale", ["info", "scan --swd-only"], "same"),
        ("emptyinfo", ["scan --swd-only"], "descriptor"),
        ("bad", ["scan --swd-only"], "malformed"),
        ("nodory", ["info"], "no dory interface"),
        ("locked", ["pads"], "the probe's lock refused dory op 0x03"),
        ("none", ["info"], "hasn't been granted"),
    ]:
        q = {"serial": s, "fake": mode} if mode != "none" else {"serial": s, "nodevice": "1"}
        r = headless(port, mode, cmds, timeout=60, **q)
        if r is None:
            result(f"fake WebUSB {mode}", ["no report from the page within 60 s"])
            continue
        res = r["results"]
        lines = [page_lines(x) for x in res]
        problems = []
        first = lambda k: (lines[k][1] or lines[k][2] or [""])[0]
        if mode == "good":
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
        result(f"fake WebUSB {mode}", problems, "; ".join(f"{' '.join(x['argv'])}: exit {x['code']}" for x in res))
    total = 4 + 7
    print(f"{total - fails} of {total} checks pass ({browser or 'no browser'})")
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
    """W1's check: native, then the page, on the probe; under the lock (taken by the caller)"""
    nat = {}
    for c in W1:
        argv = [*c.split(), "--probe", serial]
        print(f"native: dory {' '.join(argv)}")
        nat[c] = native(argv)
    run = f"c{os.getpid()}"
    # release=1: the page closes the device when it's done, so the next native dory can open it
    url = page_url(port, W1, serial=serial, run=run, release="1")
    print(f"page: {url}\n  (the grant from an earlier Connect runs it on load; if not, click Connect and pick the Dory)")
    if "--no-open" not in sys.argv:
        subprocess.Popen([chrome_path(), url])
    end = time.time() + 900
    while True:
        r = wait_report(max(1, end - time.time()), run)
        if r is None or "waiting" not in r:
            break
        print(f"page: {r['waiting']}")
    if r is None:
        print("FAIL: no report from the page within 15 minutes")
        return 1, None
    OUT.mkdir(exist_ok=True)
    f = OUT / f"webusb-w1-{datetime.datetime.now():%Y%m%d-%H%M%S}.json"
    f.write_text(json.dumps({"native": {c: {"code": v[0], "stdout": v[1], "stderr": v[2]} for c, v in nat.items()}, "page": r}, indent=2))
    print(f"browser: {r['env']['browser']}; device: {json.dumps(r.get('connected'))}")
    bad = 0
    for c, res in zip(W1, r["results"]):
        argv = [*c.split(), "--probe", serial]
        pg = page_lines(res)
        d = compare(argv, nat[c], pg)
        bad += bool(d)
        print(f"{'DIFFERS' if d else 'same   '} dory {c:7} exit {pg[0]}, {len(pg[1])} lines, page {res['ms']} ms")
        for m in d:
            print(f"     {m}")
    print(f"{len(W1) - bad} of {len(W1)} commands give the same lines (saved {f})")
    return (1 if bad else 0), f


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
    stamp = take_lock()
    try:
        if "--check" in sys.argv:
            code, _ = check(port, serial)
            sys.exit(code)
        url = f"http://localhost:{port}/?serial={serial}"
        print(f"serving {url}  (lock {LOCK} taken; Ctrl+C gives it back)")
        print("In Chrome: click Connect, pick the Dory, then a command. After the first time the page connects on load.")
        if "--no-open" not in sys.argv:
            subprocess.Popen([chrome_path(), url])
        while True:
            time.sleep(3600)
    except KeyboardInterrupt:
        pass
    finally:
        srv.shutdown()
        give_lock(stamp)


if __name__ == "__main__":
    main()
