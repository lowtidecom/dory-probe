#!/bin/bash
# PL9 (DORY-NEXT item 9): what paces a PC FIFO pass looped on the probe (~250 us, G8364)? One pass is 10 OCMD IR
# scans and 8 32-bit DR scans, about 460 TCK: 76 us at 6 MHz, 118 us at the ~3.9M TCK/s ceiling (G8463).
# Pre-registered: flat across the clock (a pass is paced by the probe's per-command or USB cost, not TCK), about
# 250 us at 6000, 3000 and 1500 kHz; at 750 kHz the TCK (~610 us) takes over. If it scales with 1/f all the way
# down, the clock is the pace and the 460-TCK count is wrong. Stock image, nothing halted, 3 runs each.
# Usage: pl9.sh DORY OUTDIR
D=$1
O=$2
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8"
mkdir -p "$O"
ex() { echo "\$ dory $*" | tee -a "$O/pl9.txt"; "$D" "$@" $P 2>&1 | tee -a "$O/pl9.txt"; echo "(rc ${PIPESTATUS[0]})" | tee -a "$O/pl9.txt"; }
ex e200 reset --khz 6000
sleep 1
for k in 6000 3000 1500 750; do
  for r in 1 2 3; do
    ex e200 profile --samples 4000 --gap-ms 0 --khz $k
  done
done
ex e200 profile --samples 400 --gap-ms 0 --host-loop --khz 6000
ex e200 status --khz 6000
ex e200 safety --khz 6000
