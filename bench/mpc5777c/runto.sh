#!/bin/bash
# N, twenty-first list: the freeze notice once JCOMP comes up from an input (Q13), and `etpu go --to` on P104
# (its WMO thread sits in `jump 0x200` at byte 0x800; 0x804 never runs, the control). Usage: runto.sh DORY OUTDIR P104.bin
D=$1
O=$2
P104=$3
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
mkdir -p "$O"
n=0
ex() {
  n=$((n + 1))
  local f=$(printf "%s/%03d.txt" "$O" $n)
  { echo "\$ dory $*"; timeout 180 "$D" "$@" $P 2>&1; echo "(rc $?)"; } > "$f"
  cat "$f"; echo
}
ex e200 status --tap-release
ex e200 status
ex e200 status
ex e200 reset --halt
ex e200 run-ram "$P104" --at 0x4007e000 --entry 0x4007e000 --stop 0x4007e472 --seconds 5.0 --swt-off
sleep 0.5
ex e200 etpu status
ex e200 etpu go --to 0x800 --wait 1
ex e200 etpu go --to 0x804 --wait 1
ex e200 etpu status
ex e200 etpu go --to 0x800 --wait 1 --json
ex e200 etpu go
ex e200 reset
sleep 1
ex e200 status
ex e200 safety
grep -h "(rc" "$O"/*.txt | sort | uniq -c
