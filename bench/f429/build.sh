#!/bin/bash
# Build ramtest for the F429's SRAM (WSL, arm-none-eabi-gcc). Out: ramtest.bin and ramtest.syms (name addr).
set -e
cd "$(dirname "$0")"
arm-none-eabi-gcc -mcpu=cortex-m4 -mthumb -O1 -g -ffreestanding -nostdlib -T ramtest.ld ramtest.c -o ramtest.elf
arm-none-eabi-objcopy -O binary ramtest.elf ramtest.bin
arm-none-eabi-nm ramtest.elf | awk '{print $3, "0x"$1}' > ramtest.syms
arm-none-eabi-size ramtest.elf | tail -1
