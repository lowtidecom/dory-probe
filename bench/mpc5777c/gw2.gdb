# gdb-z7.md GW2: range watchpoints (both DACs as one range) on the stock image's interrupt frame
set pagination off
set confirm off
set endian big
target remote :3333
python
import time
def pc():
    return int(gdb.parse_and_eval("$pc")) & 0xffffffff
tests = [
    ("R1", "watch *(char(*)[8])0x40002fac"),
    ("R2", "rwatch *(char(*)[8])0x40002fae"),
    ("R3", "awatch *(char(*)[16])0x40002fa0"),
    ("R4", "rwatch *(unsigned int *)0x40002fac"),
]
for name, cmd in tests:
    out = gdb.execute(cmd, to_string=True).strip()
    print("==%s set: %s" % (name, out))
    hits, pcs = 0, {}
    t0 = time.time()
    for i in range(20):
        try:
            gdb.execute("continue", to_string=True)
        except gdb.error as e:
            print("==%s continue %d refused: %s" % (name, i, e))
            break
        hits += 1
        p = pc()
        pcs[hex(p)] = pcs.get(hex(p), 0) + 1
    print("==%s stops %d in %.2f s; pcs %s" % (name, hits, time.time() - t0, pcs))
    if name == "R1":
        st = gdb.execute("monitor status", to_string=True)
        print("==R1 status: %s" % " | ".join(l for l in st.splitlines() if "watch" in l))
    gdb.execute("delete")
end
monitor status
detach
