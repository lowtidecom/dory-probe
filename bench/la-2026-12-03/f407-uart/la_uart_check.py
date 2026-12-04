"""la_uart_check.py DORY PROBE OUTDIR: the docs/153 spike on the F407 board. In one `dory serve` session, for each baud:
Dory's own pins captured by the probe (`la arm`, PIO + DMA, started by the next engine script), `bus uart` bit-bangs
"hello BAUD\\r\\n" on PD5 (wired to Dory GP5), the tap says what Dory's UART heard, `la read` brings the capture back.
The capture is then decoded here: every bit's width on the wire, and the bytes a UART at the nominal baud would read."""
import json, os, subprocess, sys
sys.stdout.reconfigure(encoding="utf-8")
dory, probe, outdir = sys.argv[1:4]
bauds = [int(b) for b in sys.argv[4:]] or [1200, 4800, 9600]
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

def samples(path, count, bit):
    d = open(path, "rb").read()
    v = int.from_bytes(d, "little")
    total = len(d) * 8 // count
    return [(v >> (k * count + bit)) & 1 for k in range(total)]

def runs(s):
    """(level, length) runs"""
    out, i = [], 0
    while i < len(s):
        j = i
        while j < len(s) and s[j] == s[i]:
            j += 1
        out.append((s[i], j - i)); i = j
    return out

def uart_decode(s, rate, baud):
    """8N1 at the nominal baud: a falling edge starts a byte, each bit read at its middle"""
    bit = rate / baud
    out, i = [], 1
    while i < len(s):
        if s[i - 1] == 1 and s[i] == 0:
            mid = i + bit / 2
            if int(mid + 9 * bit) >= len(s):
                break
            byte = 0
            for k in range(8):
                byte |= s[int(mid + (k + 1) * bit)] << k
            stop = s[int(mid + 9 * bit)]
            out.append((i, byte, stop))
            i = int(mid + 9 * bit)
        i += 1
    return out

def frames_by_edges(s, rate, baud):
    """each byte's start-bit falling edge, and its bit widths measured edge to edge in bit times"""
    bit = rate / baud
    rs = runs(s)
    return [(lvl, ln / bit) for lvl, ln in rs]

RATE = 1_000_000
summary = []
for baud in bauds:
    req("uart read", ["--baud", str(baud), "--seconds", "0.05", "--since", "last read"])
    a = req("la arm", ["--pin", "GP0", "--count", "8", "--rate", str(RATE), "--trigger", "script"])
    assert a["ok"], a
    text = f"hello {baud}"
    r = req("bus uart", [text + "\r\n", "--tx", "PD5", "--baud", str(baud), "--allow", "PD5"])
    got = req("uart read", ["--baud", str(baud), "--seconds", "0.3", "--since", "last read"])
    heard = got["result"]["text"] if got.get("ok") else got.get("error")
    path = os.path.join(outdir, f"gp0-7-{baud}.bin")
    rd = req("la read", ["--wait", "2", "--out", path])
    assert rd["ok"], rd
    s5 = samples(path, 8, 5)
    rs = runs(s5)
    dec = uart_decode(s5, RATE, baud)
    wire = bytes(b for _, b, _ in dec)
    bitus = 1e6 / baud
    # widths of every low/high run after the first falling edge, in bit times, rounded to 2 places
    first = next((k for k, (lvl, _) in enumerate(rs) if lvl == 0), None)
    widths = [(lvl, round(ln / (RATE / baud), 2)) for lvl, ln in rs[first:first + 40]] if first is not None else []
    res = {"baud": baud, "sent": text + "\r\n", "bus_uart": r.get("result") if r["ok"] else r.get("error"),
           "dory_uart_heard": heard, "wire_decoded": wire.decode("latin-1"), "wire_hex": wire.hex(" "),
           "stop_bits_bad": sum(1 for *_, st in dec if st != 1), "first_runs_bit_times": widths,
           "capture": rd["result"], "runs_total": len(rs)}
    summary.append(res)
    ok = wire == (text + "\r\n").encode()
    print(f"{baud:>6}: wire {wire!r} {'RIGHT' if ok else 'WRONG'}; Dory's UART heard {heard!r}")
    print("        first runs (level, bit times):", widths[:24])
json.dump(summary, open(os.path.join(outdir, "summary.json"), "w", encoding="utf-8"), indent=1)
p.stdin.close(); p.wait(timeout=30)
