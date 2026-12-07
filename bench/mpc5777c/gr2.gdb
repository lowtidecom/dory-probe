# core1-nohalt.md N11: one gdb session, Core0 full control (thread 1), Core1 read-only (thread 2)
set pagination off
set confirm off
set endian big
target remote :3333
set disassembler-options vle
info threads
echo ==t1\n
thread 1
p/x $pc
p/x $r3
x/wx 0x40010200
shell sleep 0.5
x/wx 0x40010200
echo ==t2\n
thread 2
p/x $pc
p/x $r3
x/wx 0x40010208
shell sleep 0.5
x/wx 0x40010208
echo ==t2-refused\n
python
for c in ["stepi", "set var *(unsigned int *)0x40010300 = 1", "set var $r3 = 1"]:
    try:
        gdb.execute(c)
        print("NOT REFUSED: " + c)
    except gdb.error as e:
        print("refused: %s: %s" % (c, e))
end
echo ==t1-control\n
thread 1
stepi
p/x $pc
set var *(unsigned int *)0x40010300 = 0x5a5a1234
x/wx 0x40010300
break *0x40010060
continue
echo ==after-break\n
info threads
p/x $pc
p/x $r3
delete
echo ==monitor\n
monitor status
echo ==detach\n
detach
