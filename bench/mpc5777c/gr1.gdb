# core1-nohalt.md N9: gdb on `dory e200 gdbserver --cpu 1` (read-only), gdb-multiarch -batch -nx -x gr1.gdb
set pagination off
set confirm off
set endian big
target remote :3333
set disassembler-options vle
info threads
echo ==pc\n
p/x $pc
p/x $r6
echo ==X1\n
x/2wx 0x40010208
shell sleep 0.5
x/2wx 0x40010208
echo ==refused\n
python
for c in ["continue", "stepi", "set var *(unsigned int *)0x40010300 = 1", "set var $r3 = 1"]:
    try:
        gdb.execute(c)
        print("NOT REFUSED: " + c)
    except gdb.error as e:
        print("refused: %s: %s" % (c, e))
end
echo ==monitor\n
monitor status
echo ==detach\n
detach
