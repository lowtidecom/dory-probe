#!/bin/bash
# Build the flash routines (WSL arm-none-eabi-gcc):
#   stm32f4_flm.c --> parts/flash/stm32f4.flm (x32) and stm32f4-x8.flm (x8), FLMs (ELF: PrgCode, PrgData, DevDscr,
#   the entry points by symbol)
# The .flm files are committed; host/src/flm.rs's tests check what's in them.
# armv6-m (cortex-m0): Thumb-1 and BL only. It runs on an M4, and it's what host/src/fake_thumb.rs interprets, so
# the fake bench runs these same bytes.
set -e
cd "$(dirname "$0")"
out=../../parts/flash
mkdir -p "$out"
for v in stm32f4:2 stm32f4-x8:0; do
  name=${v%%:*}
  ps=${v##*:}
  arm-none-eabi-gcc -mcpu=cortex-m0 -mthumb -Os -ffreestanding -nostdlib -fno-common -fno-jump-tables \
    -DPSIZE_BITS=$ps -Wall -Wextra -Werror -Wl,-n -T flm.ld stm32f4_flm.c -o "$out/$name.flm"
  arm-none-eabi-strip --strip-debug "$out/$name.flm"
  arm-none-eabi-nm "$out/$name.flm" | grep -E ' (Init|UnInit|EraseSector|ProgramPage|FlashDevice)$'
  arm-none-eabi-size -A "$out/$name.flm" | grep -E 'PrgCode|PrgData|DevDscr'
  # nothing 32-bit but BL
  if arm-none-eabi-objdump -d -j PrgCode "$out/$name.flm" | grep -E $'^ +[0-9a-f]+:\t[0-9a-f]{4} [0-9a-f]{4} ' | grep -v -E $'\tbl\t'; then
    echo "$name: a 32-bit instruction other than BL"
    exit 1
  fi
done
