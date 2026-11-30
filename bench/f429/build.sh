#!/bin/bash
# Build ramtest for the F429's SRAM (WSL, arm-none-eabi-gcc). Out: ramtest.bin and ramtest.syms (name addr), and
# ramtest_flash.bin/.syms, the same program linked for flash at 0x08000000.
set -e
cd "$(dirname "$0")"
arm-none-eabi-gcc -mcpu=cortex-m4 -mthumb -O1 -g -ffreestanding -nostdlib -T ramtest.ld ramtest.c -o ramtest.elf
arm-none-eabi-objcopy -O binary ramtest.elf ramtest.bin
arm-none-eabi-nm ramtest.elf | awk '{print $3, "0x"$1}' > ramtest.syms
arm-none-eabi-size ramtest.elf | tail -1
# the flash build (ramtest_flash.ld): for FPB breakpoints, which need code below 0x20000000
arm-none-eabi-gcc -mcpu=cortex-m4 -mthumb -O1 -g -ffreestanding -nostdlib -DFLASH_IMAGE -T ramtest_flash.ld ramtest.c -o ramtest_flash.elf
arm-none-eabi-objcopy -O binary ramtest_flash.elf ramtest_flash.bin
arm-none-eabi-nm ramtest_flash.elf | awk '{print $3, "0x"$1}' > ramtest_flash.syms
arm-none-eabi-size ramtest_flash.elf | tail -1
# tckmeter: the target times JTAG's TDI (TIM2 input capture on PA15), for host/examples/tckmeter.rs
arm-none-eabi-gcc -mcpu=cortex-m4 -mthumb -O1 -g -ffreestanding -nostdlib -T ramtest.ld tckmeter.c -o tckmeter.elf
arm-none-eabi-objcopy -O binary tckmeter.elf tckmeter.bin
arm-none-eabi-nm tckmeter.elf | awk '{print $3, "0x"$1}' > tckmeter.syms
arm-none-eabi-size tckmeter.elf | tail -1
