# GD3 with --cpu 1 on the stock image (Core1 held in reset)
set pagination off
set confirm off
set endian big
target remote :3333
info threads
p/x $pc
detach
