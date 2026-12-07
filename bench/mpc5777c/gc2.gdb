# N, twenty-second list item 2, GC2: vCont and non-stop on the two-thread gdbserver (devb_dual, Core1 read-only as
# thread 2). gdb-multiarch -batch -nx -x gc2.gdb. Each command through t() so one refusal doesn't end the script.
# gdb's batch mode only takes a stop notification while a foreground command waits for one (run b, 2026-12-07: an
# `interrupt` after `continue &` reached the server, which halted Core0 and sent %Stop, but gdb's thread list never
# caught up), so the stops gdb checks are foreground ones; the background pair is checked in the server's log.
# Run c: run b hung after the watchpoint stop, as gdb pauses Core1 (vCont;t:2) to step Core0 off it and waited for a
# stop that couldn't come; Core1 now answers that with a stop reply and runs on. gdb caches memory in non-stop, so the
# two reads of the counters have a dcache flush between them. Run d: `continue &` and `interrupt` from a Python
# batch script never reach the server (run c), so they're gone (run a has that pair in the server log); detach no longer
# resets the connection (the server reads what gdb still sends before closing).
set pagination off
set confirm off
set endian big
set non-stop on
target remote :3333
python
import time
def t(c):
    try:
        print(gdb.execute(c, to_string=True), end="")
    except gdb.error as e:
        print("error: %s: %s" % (c, e))
end
echo ==connect\n
python t("info threads")
python t("monitor safety")
echo ==Core1 counts while Core0 stopped\n
python t("x/4wx 0x40040000")
python time.sleep(0.5)
python t("maint flush dcache")
python t("x/4wx 0x40040000")
echo ==t1 watch STEPS0, continue in the foreground\n
python t("thread 1")
python t("watch *(unsigned int *)0x40040004")
python t("continue")
python t("p/x $pc")
python t("info threads")
python t("delete")
echo ==t1 stepi\n
python t("stepi")
python t("p/x $pc")
python t("stepi")
python t("p/x $pc")
echo ==ncf\n
python t("monitor safety")
echo ==t2 refused\n
python t("thread 2")
python t("stepi")
python t("set var *(unsigned int *)0x40040010 = 1")
python t("interrupt")
echo ==status\n
python t("monitor status")
python t("monitor safety")
echo ==detach\n
python t("detach")
