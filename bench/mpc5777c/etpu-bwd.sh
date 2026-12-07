#!/bin/bash
# N, twenty-second list item 1: eTPU data breakpoints on P210 (Set 2 on eTPU_C, CRANK's frame at SDM 0x180, CPBA 0x30;
# Set 2's auto header: LAST_TOOTH_TCR1_TIME 24 bits at 0x0D, so word 0x18C written every tooth; TOOTH_COUNTER_GAP
# 8 bits at 0x10, the top byte of word 0x190). Pre-registered: each `--data` on a word CRANK writes halts eTPU_C with
# DS HWB and the slot's BP bit; a value it never writes (0xEE in the gap counter) and an unused word (0x3FF0) don't
# halt (exit 3) and leave the engine running; the slot is clear after each (`break --clear --slot 2` reads BWC 0).
# Usage: etpu-bwd.sh DORY OUTDIR P210.bin
D=$1
O=$2
P210=$3
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
mkdir -p "$O"
n=0
ex() {
  n=$((n + 1))
  local f=$(printf "%s/%03d.txt" "$O" $n)
  { echo "\$ dory $*"; timeout 180 "$D" "$@" $P 2>&1; echo "(rc $?)"; } > "$f"
  cat "$f"; echo
}
ex e200 reset --halt
ex e200 run-ram "$P210" --at 0x4007b000 --entry 0x4007e000 --stop 0x4007e6ee --seconds 30 --swt-off
sleep 0.5
ex e200 etpu status --engine c
ex e200 etpu go --data 0xffe0818c --engine c --wait 2
ex e200 etpu go --engine c
ex e200 etpu go --data 0x190 --value 0x01000000 --engine c --wait 2
ex e200 etpu go --engine c
ex e200 etpu go --data 0x190 --value 0xee000000 --engine c --wait 2
ex e200 etpu go --data 0x3ff0 --rw any --engine c --wait 2
ex e200 etpu break --data 0x18c --engine c --wait 2 --json
ex e200 etpu break --clear --slot 2 --engine c
ex e200 etpu go --engine c
ex e200 etpu status --engine c
ex e200 reset
sleep 1
ex e200 status
ex e200 safety
grep -h "(rc" "$O"/*.txt | sort | uniq -c
