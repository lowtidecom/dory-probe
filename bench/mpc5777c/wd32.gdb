# N, thirty-second list item 1, WD32's gdb half (wd32.sh): a watch that hits alongside one that must not, each pair
# 10 continues. G1: watch X0 (hits) + rwatch X0 (Core0 never loads it). G2: awatch X0 (hits) + awatch X1 (Core1's).
set pagination off
set confirm off
set endian big
target remote :3333
python
# gdb prints a stop to stdout, not to execute's string (run 1), so each stop's watchpoints come from the stop event
last = []
def on_stop(ev):
    last.append(ev)
gdb.events.stop.connect(on_stop)
TYPES = {gdb.BP_HARDWARE_WATCHPOINT: "watch", gdb.BP_READ_WATCHPOINT: "rwatch", gdb.BP_ACCESS_WATCHPOINT: "awatch"}
def pair(name, hit, ctl):
    gdb.execute(hit, to_string=True)
    gdb.execute(ctl, to_string=True)
    kinds = {}
    for i in range(10):
        del last[:]
        try:
            gdb.execute("continue", to_string=True)
        except gdb.error as e:
            print("==%s continue %d refused: %s" % (name, i, e))
            break
        ev = last[-1] if last else None
        if isinstance(ev, gdb.BreakpointEvent):
            k = ",".join("%s %d %s" % (TYPES.get(b.type, b.type), b.number, b.location or b.expression) for b in ev.breakpoints)
        else:
            k = "other %s" % type(ev).__name__
        pc = int(gdb.parse_and_eval("$pc")) & 0xffffffff
        k = "%s pc 0x%08x" % (k, pc)
        kinds[k] = kinds.get(k, 0) + 1
    print("==%s stops %s" % (name, kinds))
    gdb.execute("delete")
pair("G1", "watch *(unsigned int *)0x40010200", "rwatch *(unsigned int *)0x40010200")
pair("G2", "awatch *(unsigned int *)0x40010200", "awatch *(unsigned int *)0x40010208")
end
detach
