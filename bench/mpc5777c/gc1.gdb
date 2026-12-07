# gdb-z7.md GC1: the two-thread gdbserver on devb_dual, Core1 read-only as thread 2. gdb-multiarch -batch -nx -x gc1.gdb
set pagination off
set confirm off
set endian big
target remote :3333
info threads
echo ==ncf connect

monitor safety
echo ==t1

thread 1
p/x $pc
echo ==t2

thread 2
p/x $pc
info registers r0 r1 lr
echo ==watch STEPS0 on Core0

thread 1
watch *(unsigned int *)0x40040004
continue
p/x $pc
delete
echo ==STEPS1 while Core0 halted

x/4wx 0x40040000
shell sleep 0.5
x/4wx 0x40040000
thread 2
p/x $pc
echo ==ncf halted

monitor safety
echo ==t1 stepi

thread 1
stepi
p/x $pc
stepi
p/x $pc
echo ==t2 refused

thread 2
python
for c in ["stepi", "set var $r3 = 1", "set var *(unsigned int *)0x40040010 = 1"]:
    try:
        gdb.execute(c)
        print("NOT REFUSED: " + c)
    except gdb.error as e:
        print("refused: %s: %s" % (c, e))
end
echo ==status

monitor status
echo ==ncf end

monitor safety
echo ==detach

detach
