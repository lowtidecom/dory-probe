#!/bin/bash
# Builds stub_board.json (dory e200 stub's image) with CodeWarrior MCU 10.5 (the brief's flags, no small-data
# areas: nothing sets r2/r13 before a stub call). Needs CW's MPC5606B.h, which isn't in this repository.
set -e
cd "$(dirname "$0")"
CW="C:/Freescale/CW MCU v10.5"
T="$CW/MCU/PA_Tools/Command_Line_Tools"
D="$CW/MCU/lib/wizard_data/PA/DataBase/derivatives"
"$T/mwcceppc.exe" -proc zen -big -vle -ppc_asm_to_vle -use_isel on -fp soft -model absolute -abi eabi \
  -sdata 0 -sdata2 0 -opt level=2 -c -nostdinc -nosyspath -i . -I"$D" -msgstyle parseable -o stub.obj stub.c
"$T/mwldeppc.exe" -proc zen -big -fp soft -model absolute -abi eabi -sdata 0 -sdata2 0 -nostdlib \
  -lcf stub.lcf -m init -heapsize 0 -stacksize 0 -genbinary none -map stub.MAP \
  -srec stub.mot -sreclength 32 -sortsrec -o stub.elf stub.obj
"$T/mwldeppc.exe" -dis stub.elf > stub.dis 2>&1 || true
python -I ../stub_image.py stub.mot stub.MAP stub_board.json init leds keys adc adcp padr
