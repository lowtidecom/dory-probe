set pagination off
set confirm off
set endian big
set remotetimeout 120
target remote :3342
load /home/bench/forN/devb_blink-rchw.elf
x/2wx 0x800000
detach
