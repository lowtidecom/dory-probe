#!/bin/bash
# BM2 (item 7): BM1 found no input cell for any pad (the pulls moved nothing under SAMPLE), while the odd cell above
# each control cell followed the core's drive. Is that cell the pad (and SAMPLE turns the pulls off, as on the
# MPC5606BK), or the output path only? Pulls only, nothing driven: `bs survey` (GPDI against SAMPLE, pulled up then
# down) and `bs pulls-off` (how long a pulled floating pad keeps its level with SAMPLE loaded), with BM1's map.
# Pre-registered: GPDI follows the pulls on every floating pad; the mapped cell doesn't (BM1), and pulls-off says the
# level fades under SAMPLE, so the cell is the pad with its pulls off. If pulls-off shows the level kept, the cell
# isn't the pad's input.
# Usage: bm2.sh DORY OUTDIR MAP
D=$1
O=$2
M=$3
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
mkdir -p "$O"
cd "$(dirname "$0")"
ex() { echo "\$ dory $*" | tee -a "$O/bm2.txt"; "$D" "$@" $P 2>&1 | tee -a "$O/bm2.txt"; echo "(rc ${PIPESTATUS[0]})" | tee -a "$O/bm2.txt"; }
ex bs survey --board devb-pins.csv --map "$M" --out "$O/survey.json"
ex bs pulls-off --board devb-pins.csv --map "$M" --out "$O/pulls-off.json"
ex e200 status
ex e200 safety
# Run b (bm2b, the one that answered it): BM1's map has no input cells, so survey and pulls-off above compare
# nothing. devb-map-oddin.json is BM1's map with each pin's output cell named as its input too, then the same
# two commands with --map devb-map-oddin.json (nexus-runs/bm2-n23/bm2b.txt).
