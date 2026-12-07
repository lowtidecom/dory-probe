# gdb-z7.md GW1: gdb watchpoints on the stock image (Core0's DACs), on the interrupt frame's saved SRR0
set pagination off
set confirm off
set endian big
target remote :3333
python
import time
A = 0x40002fac
def word():
    return int(gdb.parse_and_eval("*(unsigned int *)%d" % A)) & 0xffffffff
def pc():
    return int(gdb.parse_and_eval("$pc")) & 0xffffffff
for kind in ["watch", "rwatch", "awatch"]:
    out = gdb.execute("%s *(unsigned int *)0x%x" % (kind, A), to_string=True).strip()
    print("==%s set: %s" % (kind, out))
    hits, pcs, vals, kinds = 0, {}, {}, {}
    t0 = time.time()
    for i in range(20):
        try:
            r = gdb.execute("continue", to_string=True)
        except gdb.error as e:
            print("==%s continue %d refused: %s" % (kind, i, e))
            break
        hits += 1
        k = "watch" if "atchpoint" in r and "Hardware watchpoint" in r else ("rwatch" if "read watchpoint" in r else ("awatch" if "access (read/write) watchpoint" in r else "other"))
        kinds[k] = kinds.get(k, 0) + 1
        p = pc()
        pcs[hex(p)] = pcs.get(hex(p), 0) + 1
        v = word()
        vals[hex(v)] = vals.get(hex(v), 0) + 1
        if i < 2:
            print("==%s hit %d: %s" % (kind, i, " | ".join(l for l in r.splitlines() if l.strip())))
    dt = time.time() - t0
    print("==%s hits %d in %.2f s; stops %s; pcs %s; words %s" % (kind, hits, dt, kinds, pcs, vals))
    gdb.execute("delete")
end
monitor status
detach
