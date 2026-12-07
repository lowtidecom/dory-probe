# gdb-z7.md GD3: gdb on the stock image, Core0 thread, the README's claims one by one
set pagination off
set confirm off
set endian big
target remote :3333
echo ==threads\n
info threads
echo ==regs\n
p/x $pc
p/x $r1
p/x $msr
p/x $lr
info registers r0 r3 cr ctr xer
echo ==mem\n
info mem
x/2wx 0x800000
x/wx 0x4007ff00
set $save = *(unsigned int *)0x4007ff00
set var *(unsigned int *)0x4007ff00 = 0x5a5a1234
x/wx 0x4007ff00
set var *(unsigned int *)0x4007ff00 = $save
x/wx 0x4007ff00
echo ==hbreak\n
hbreak *0x0081aa2c
continue
p/x $pc
continue
p/x $pc
delete
echo ==stepi\n
stepi
p/x $pc
stepi
p/x $pc
echo ==refused\n
python
for c in ["thread 2", "rwatch *(unsigned int *)0x4007ff00"]:
    try:
        gdb.execute(c)
        print("NOT REFUSED: " + c)
    except gdb.error as e:
        print("refused: %s: %s" % (c, e))
end
info breakpoints
python
try:
    gdb.execute("stepi")
    print("stepi with rwatch set: ok, pc " + hex(int(gdb.parse_and_eval("$pc")) & 0xffffffff))
except gdb.error as e:
    print("refused: stepi with rwatch set: %s" % e)
end
delete
echo ==monitor\n
monitor status
monitor dis
monitor safety
monitor edma a
monitor etpu status a
echo ==reset\n
monitor reset halt
maint flush register-cache
p/x $pc
echo ==detach\n
detach
