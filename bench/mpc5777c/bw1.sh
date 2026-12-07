#!/bin/bash
# boot-writes.md: every store to the safety and clock blocks during the stock image's boot, one DAC range a boot.
# Usage: bw1.sh DORY OUTDIR
D=$1
O=$2
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
L=$(dirname "$0")/dual-loop.bin
mkdir -p "$O"
run() { local n=$1; shift; { echo "\$ dory $*"; timeout 300 "$D" "$@" $P; echo "(rc $?)"; } > "$O/$n.txt" 2>&1; }
cap() { local n=$1; shift; timeout 300 "$D" e200 capture "$@" --json $P > "$O/$n.json" 2> "$O/$n.err"; echo "$n rc=$? hits $(jq '.result.hits | length' "$O/$n.json")" | tee -a "$O/score.txt"; }
# controls on dual-loop: Core0's X0 store (e_stw r3,0(r4) at 0x4001_0060) inside a range, then a range it misses
for b in 1 2 3; do
  run c$b-rh e200 reset --halt
  run c$b-load e200 run-ram "$L" --at 0x40010000 --swt-off
  sleep 0.5
  cap c$b-in 0x40010200 --end 0x40010204 --count 5 --seconds 2
  run c$b-go e200 go
  cap c$b-out 0x40010204 --end 0x40010208 --count 5 --seconds 2 --quiet
done
R="FCCU:0xC3F80000:0xC3F80114 SWT:0xFFF34000:0xFFF3801C SIUCLK:0xC3F90980:0xC3F909E4 PLLDIG:0xFFE74000:0xFFE74034 CMU:0xC3E6C200:0xC3E6C41C ERM:0xFFF60000:0xFFF60238"
for r in $R; do
  IFS=: read name lo hi <<< "$r"
  for b in 1 2 3; do
    run $name-b$b-entry e200 reset --halt --entry
    cap $name-b$b $lo --end $hi --count 200 --seconds 3 --quiet
  done
done
run end-reset e200 reset
sleep 1
run end-status e200 status
cat "$O/end-status.txt"
