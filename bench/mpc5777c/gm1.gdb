set endian big
set architecture powerpc:common
set remotetimeout 60
target remote :3333
monitor status
monitor safety
monitor edma
monitor etpu status
monitor etpu status c
monitor dis
monitor reset halt
maint flush register-cache
p/x $pc
monitor status
monitor nope
detach
