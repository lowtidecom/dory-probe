/* The same program in the STM32F429's flash (0x08000000), its data in SRAM1, for what needs code in the Cortex-M4's
 * code region: FPB version 1 breakpoints only match below 0x20000000 (Armv7-M §C1.11), so `dory bp` can't be tested on
 * the SRAM image. Every variable is zero at start (reset() clears .data). */
MEMORY { FLASH (rx) : ORIGIN = 0x08000000, LENGTH = 64K
         RAM (rwx) : ORIGIN = 0x20000000, LENGTH = 64K }
_estack = ORIGIN(RAM) + LENGTH(RAM);
ENTRY(reset)
SECTIONS {
  .text : { KEEP(*(.vectors)) *(.text*) *(.rodata*) } > FLASH
  .data (NOLOAD) : { _sdata = .; *(.data*) *(.bss*) *(COMMON) _edata = .; } > RAM
}
