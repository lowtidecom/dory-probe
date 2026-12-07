#!/bin/bash
# N, twenty-second list item 1: eTPU data breakpoints on P210 (Set 2 on eTPU_C, CRANK's frame at SDM 0x180, CPBA 0x30).
# Second pre-registration (run b). Run a guessed from Set 2's header that CRANK writes 0x18c every tooth and halted on
# nothing (5/5 exit 3); etpu-bwd-diag.sh then read the frame three times: 0x180 and 0x19c change, 0x18c doesn't, and
# a BWAM 0x3f80 write break or a read-or-write break on 0x18c both halt (the mechanism works; the word was wrong).
# Pre-registered: a write break on 0x180 and on 0x19c halts eTPU_C; a read-or-write break on 0x18c halts (CRANK reads
# it); a write break on 0x18c, a write of 0xEE to 0x19c's top byte and any access to 0x3FF0 don't halt (exit 3) and
# leave the engine running; `break --data 0x180 --wait` halts, `break --clear --slot 2` reads BWC 0.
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
ex e200 etpu go --data 0xffe08180 --engine c --wait 2
ex e200 etpu go --engine c
ex e200 etpu go --data 0x19c --engine c --wait 2
ex e200 etpu go --engine c
ex e200 etpu go --data 0x18c --rw any --engine c --wait 2
ex e200 etpu go --engine c
ex e200 etpu go --data 0x18c --engine c --wait 2
ex e200 etpu go --data 0x19c --value 0xee000000 --engine c --wait 2
ex e200 etpu go --data 0x3ff0 --rw any --engine c --wait 2
ex e200 etpu break --data 0x180 --engine c --wait 2 --json
ex e200 etpu break --clear --slot 2 --engine c
ex e200 etpu go --engine c
ex e200 etpu status --engine c
ex e200 reset
sleep 1
ex e200 status
ex e200 safety
grep -h "(rc" "$O"/*.txt | sort | uniq -c
