#!/bin/bash
# Build the flash routines (WSL arm-none-eabi-gcc):
#   stm32f4_flm.c --> parts/flash/stm32f4.flm, an FLM (ELF: PrgCode, PrgData, DevDscr, the entry points by symbol)
# The .flm is committed; host/src/flm.rs's tests check what's in it.
set -e
cd "$(dirname "$0")"
out=../../parts/flash
mkdir -p "$out"
arm-none-eabi-gcc -mcpu=cortex-m4 -mthumb -Os -ffreestanding -nostdlib -fno-common -fno-jump-tables \
  -Wall -Wextra -Werror -Wl,-n -T flm.ld stm32f4_flm.c -o "$out/stm32f4.flm"
arm-none-eabi-strip --strip-debug "$out/stm32f4.flm"
arm-none-eabi-nm "$out/stm32f4.flm" | grep -E ' (Init|UnInit|EraseSector|ProgramPage|FlashDevice)$'
arm-none-eabi-size -A "$out/stm32f4.flm" | grep -E 'PrgCode|PrgData|DevDscr'
