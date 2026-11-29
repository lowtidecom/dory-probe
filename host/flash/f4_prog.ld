SECTIONS { . = 0x20000000; .text : { *(.text.prog) *(.text.stop) *(.text*) } }
