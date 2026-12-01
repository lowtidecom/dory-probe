#!/usr/bin/env python3
"""The WebUSB spike's server (dulse-design docs/148, step W0): the page in page/, the wasm from the crate,
and the headers SharedArrayBuffer needs (COOP same-origin, COEP require-corp).

  python web/serve.py           build, take the F429 bench lock, serve, open the page in Chrome. Click
                                Grant once and pick the Dory; both transports run and print here.
                                Ctrl+C stops the server and gives the lock back.
  python web/serve.py --test    no hardware: headless Chrome on the fake WebUSB, every mode, both
                                transports, plus one run without the isolation headers. Exit 1 on a fail.

Options: --port N (8796), --no-build, --no-open, --serial S (the F429's Dory by default), --chrome PATH.
"""
import datetime
import http.server
import json
import os
import shutil
import socketserver
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
PAGE = HERE / "page"
WASM = HERE / "target" / "wasm32-unknown-unknown" / "release" / "dory_web.wasm"
OUT = HERE.parent / "out"
LOCK = Path("C:/h/locks/nucleo-f429.lock")
F429_DORY = "D63AAE3CF3F431C4"
TYPES = {".html": "text/html", ".js": "text/javascript", ".wasm": "application/wasm", ".json": "application/json"}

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

    def send_file(self, path, isolate):
        try:
            body = path.read_bytes()
        except OSError:
            self.send_error(404)
            return
        self.send_response(200)
        self.send_header("Content-Type", TYPES.get(path.suffix, "application/octet-stream"))
        self.send_header("Cache-Control", "no-store")
        if isolate:
            self.send_header("Cross-Origin-Opener-Policy", "same-origin")
            self.send_header("Cross-Origin-Embedder-Policy", "require-corp")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        path = self.path.split("?")[0]
        # /noiso/ is the same page without the isolation headers: the test's check that they matter
        isolate = not path.startswith("/noiso/")
        if not isolate:
            path = path[len("/noiso"):]
        name = path.lstrip("/") or "index.html"
        if name == "dory_web.wasm":
            self.send_file(WASM, isolate)
        elif "/" in name or name.startswith("."):
            self.send_error(404)
        else:
            self.send_file(PAGE / name, isolate)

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
    r = subprocess.run(["cargo", "build", "--release", "--target", "wasm32-unknown-unknown"], cwd=HERE)
    if r.returncode != 0:
        sys.exit("FAIL: wasm build")


def chrome_path():
    p = arg("--chrome")
    if p:
        return p
    for c in [os.path.expandvars(r"%ProgramFiles%\Google\Chrome\Application\chrome.exe"),
              os.path.expandvars(r"%ProgramFiles(x86)%\Google\Chrome\Application\chrome.exe"),
              os.path.expandvars(r"%LocalAppData%\Google\Chrome\Application\chrome.exe"),
              shutil.which("google-chrome") or "", shutil.which("chromium") or ""]:
        if c and Path(c).exists():
            return c
    sys.exit("FAIL: no Chrome found (--chrome PATH)")


def one_line(r):
    if "dap_info" in r:
        i = r["dap_info"]
        ev = r.get("engine_version")
        usb = r.get("from_usb_descriptor") or []
        note = f" ({', '.join(usb)} empty in DAP_Info, from the USB descriptor)" if usb else ""
        return (f"DAP_Info: vendor {i['vendor']!r}, product {i['product']!r}, serial {i['serial']!r}, "
                f"firmware {i['firmware']!r}{note}, capabilities {json.dumps(i['capabilities'])}; "
                f"engine version {json.dumps(ev)}")
    return f"FAILED: {r.get('error')}"


def summary(r):
    e = r["env"]
    print(f"browser: {e['browser']}")
    print(f"JSPI present: {e['jspi']}   cross-origin isolated: {e['cross_origin_isolated']}")
    print(f"JSPI        ({r['jspi_ms']} ms): {one_line(r['jspi'])}")
    print(f"two workers ({r['workers_ms']} ms): {one_line(r['workers'])}")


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


# --test: each run is a URL and what both transports must give
def expect_info(serial):
    def check(r):
        i = r.get("dap_info")
        if not i:
            return f"no DAP_Info: {r.get('error')}"
        want = {"vendor": "Dulse", "product": "Dory CMSIS-DAP (fake)", "serial": serial, "firmware": "2.3.1-fake"}
        bad = [f"{k} {i.get(k)!r}, want {v!r}" for k, v in want.items() if i.get(k) != v]
        return "; ".join(bad) or None
    return check


def expect_from_usb(serial):
    """emptyinfo: the probe answers every string empty, so product, serial and firmware come from the descriptor"""
    def check(r):
        i = r.get("dap_info")
        if not i:
            return f"no DAP_Info: {r.get('error')}"
        want = {"vendor": "", "product": "Dory CMSIS-DAP (fake)", "serial": serial, "firmware": "d.03 (USB bcdDevice)"}
        bad = [f"{k} {i.get(k)!r}, want {v!r}" for k, v in want.items() if i.get(k) != v]
        if r.get("from_usb_descriptor") != ["product", "serial", "firmware"]:
            bad.append(f"from_usb_descriptor {r.get('from_usb_descriptor')!r}")
        return "; ".join(bad) or None
    return check


def no_fill(r):
    return None if r.get("from_usb_descriptor") == [] else f"from_usb_descriptor {r.get('from_usb_descriptor')!r}, want []"


def expect_engine(v):
    return lambda r: None if r.get("engine_version") == v else f"engine_version {r.get('engine_version')!r}, want {v}"


def expect_error(text):
    return lambda r: None if text in str(r.get("error", "")).lower() else f"want an error with {text!r}, got {json.dumps(r)[:200]}"


def expect_engine_error(text):
    def check(r):
        ev = r.get("engine_version")
        return None if isinstance(ev, dict) and text in ev.get("error", "") else f"engine_version {ev!r}, want an error with {text!r}"
    return check


def run_tests(port):
    s = "FAKE0123456789AB"
    info, eng, usb = expect_info(s), expect_engine(2), expect_from_usb(s)
    runs = [
        ("good", f"/?fake=good&serial={s}&report=1", [info, no_fill, eng], [info, no_fill, eng], True),
        ("emptyinfo", f"/?fake=emptyinfo&serial={s}&report=1", [usb, eng], [usb, eng], True),
        ("stale", f"/?fake=stale&serial={s}&report=1", [info, eng], [info, eng], True),
        ("bad", f"/?fake=bad&serial={s}&report=1", [expect_error("malformed")], [expect_error("malformed")], True),
        ("nodory", f"/?fake=nodory&serial={s}&report=1", [info, expect_engine_error("not claimed")],
         [info, expect_engine_error("not claimed")], True),
        ("no COOP/COEP", f"/noiso/?fake=good&serial={s}&report=1", [info, eng], [expect_error("not cross-origin isolated")], False),
    ]
    chrome = chrome_path()
    fails = 0
    for k, (name, url, want_jspi, want_workers, iso) in enumerate(runs):
        run = f"t{os.getpid()}-{k}"
        url += f"&run={run}"
        prof = tempfile.mkdtemp(prefix="dory-webusb-test-")
        p = subprocess.Popen([chrome, "--headless=new", f"--user-data-dir={prof}", "--no-first-run",
                              "--no-default-browser-check", "--disable-extensions", f"http://localhost:{port}{url}"],
                             stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        try:
            r = wait_report(45, run)
        finally:
            # this run's own Chrome, by its PID and its children (never by name)
            subprocess.run(["taskkill", "/PID", str(p.pid), "/T", "/F"], capture_output=True)
            p.wait()
            shutil.rmtree(prof, ignore_errors=True)
        if r is None:
            print(f"FAIL {name}: no report from the page within 45 s")
            fails += 1
            continue
        problems = []
        if not r["env"]["jspi"]:
            problems.append("no JSPI in this Chrome")
        if r["env"]["cross_origin_isolated"] != iso:
            problems.append(f"cross_origin_isolated {r['env']['cross_origin_isolated']}, want {iso}")
        for label, checks, res in (("jspi", want_jspi, r["jspi"]), ("workers", want_workers, r["workers"])):
            for c in checks:
                m = c(res)
                if m:
                    problems.append(f"{label}: {m}")
        status = "FAIL" if problems else "ok  "
        fails += bool(problems)
        print(f"{status} {name:13} jspi {r['jspi_ms']:4} ms: {one_line(r['jspi'])[:90]}")
        print(f"     {'':13} workers {r['workers_ms']:4} ms: {one_line(r['workers'])[:90]}")
        for m in problems:
            print(f"     {m}")
    print(f"{len(runs) - fails} of {len(runs)} runs pass ({r['env']['browser'] if r else 'no browser'})")
    return 1 if fails else 0


def take_lock():
    stamp = f"dory-f-webusb web/serve.py pid {os.getpid()} {datetime.datetime.now():%Y-%m-%d %H:%M}\n"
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


def main():
    port = int(arg("--port", "8796"))
    serial = arg("--serial", F429_DORY)
    if "--no-build" not in sys.argv:
        build()
    if not WASM.exists():
        sys.exit(f"FAIL: no {WASM}")
    srv = Server(("127.0.0.1", port), Handler)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    if "--test" in sys.argv:
        code = run_tests(port)
        srv.shutdown()
        sys.exit(code)
    stamp = take_lock()
    url = f"http://localhost:{port}/?serial={serial}&report=1"
    print(f"serving {url}  (lock {LOCK} taken; Ctrl+C gives it back)")
    print("In Chrome: click Grant, pick the Dory, click Connect. After the first time the page runs on load.")
    if "--no-open" not in sys.argv:
        subprocess.Popen([chrome_path(), url])
    OUT.mkdir(exist_ok=True)
    try:
        while True:
            r = wait_report(3600)
            if r is None:
                continue
            f = OUT / f"webusb-{datetime.datetime.now():%Y%m%d-%H%M%S}.json"
            f.write_text(json.dumps(r, indent=2))
            print()
            summary(r)
            print(f"(saved {f})")
    except KeyboardInterrupt:
        pass
    finally:
        srv.shutdown()
        give_lock(stamp)


if __name__ == "__main__":
    main()
