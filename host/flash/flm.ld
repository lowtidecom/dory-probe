/* An FLM's layout (ARM's Target.lin): code linked at 0, then the routine's data, then the device table */
SECTIONS {
    PrgCode 0 : { *(.text*) *(.rodata*) }
    PrgData : { *(.data*) *(.bss*) *(COMMON) }
    DevDscr : { KEEP(*(DevDscr)) }
    /DISCARD/ : { *(.ARM.exidx*) *(.ARM.attributes) *(.comment) }
}
