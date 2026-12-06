# core1-nohalt.md N10 (control): gdb on `dory e200 gdbserver --cpu 1 --allow-ncf42`, which halts both cores
set pagination off
set confirm off
set endian big
target remote :3333
info threads
thread 2
p/x $pc
p/x $r6
detach
