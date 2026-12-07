# gdb-z7.md run G1: gdb-multiarch -batch -nx -x gdb1.gdb, with `dory e200 gdbserver --port 3333` listening
set pagination off
set confirm off
set endian big
target remote :3333
set disassembler-options vle
info threads
echo ==T1 pc\n
p/x $pc
p/x $r6
thread 2
echo ==T2 pc\n
p/x $pc
p/x $r6
x/4wx 0x40010200
echo ==dis\n
x/3i 0x4001005c
thread 1
echo ==stepi\n
stepi
p/x $pc
stepi
p/x $pc
echo ==break0\n
break *0x40010060
continue
p/x $pc
info threads
delete
echo ==setr3\n
set var $r3 = 0x1000
stepi
x/wx 0x40010200
p/x $pc
echo ==break1\n
break *0x400101ae
continue
p/x $pc
info threads
delete
echo ==detach\n
detach
