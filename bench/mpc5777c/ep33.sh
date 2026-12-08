#!/bin/bash
# N, thirty-third list item 2 (EP33, pre-registered 2026-12-07): `e200 etpu params` on m77-etpu's P210 image
# (p210.vle.pre.bin sha256 9ce39087...), which stops Core0 at done with Set 2 running on eTPU_C: CRANK ch0, FUEL ch2,
# TOOTHGEN ch4, SPARK ch5, KNOCK_WINDOW ch6, CAM ch9 (`etpu profile`, G8068). Predictions:
#   each channel's CnCR names the function `etpu profile` gave (CFS CRANK 1, FUEL 2, KNOCK 3, SPARK 4, TOOTHGEN 5,
#   CAM 0); FUEL's frame at SDM+0x240, SPARK's +0x260, KNOCK's +0x290 (m77-etpu)
#   CRANK read 5 times 100 ms apart: TOOTH_COUNT and TOOTH_TIME change (TOOTHGEN feeds it), PHYSICAL_CRANK_TEETH not
#   the engines are never halted (`etpu status --engine c` running before and after), NCF the same before and after
# Usage: ep33.sh DORY HEADERS OUTDIR
D=$1
N=$2
O=$3
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
mkdir -p "$O"
NAMES=""
for h in crank cam toothgen fuel spark knock_window; do NAMES="$NAMES --names $N/etpu_${h}_auto.h"; done
n=0
run() {
  local name=$1; shift
  n=$((n + 1))
  local f=$(printf "%s/%03d-%s" "$O" $n "$name")
  { echo "\$ dory $* $P"; timeout 120 "$D" "$@" $P; echo "(rc $?)"; } > "$f.txt" 2>&1
  echo "$name $(tail -1 "$f.txt") | $(grep -h "CnCR\|CFS\|changed\|running\|halted\|frame" "$f.txt" | head -3 | tr '\n' ' ')" | tee -a "$O/score.txt"
}
look() {
  "$D" e200 safety --json $P > "$O/$1-safety.json" 2>/dev/null
  echo "$1 ncf_s $(jq -c '.result.fccu.ncf_s' "$O/$1-safety.json")" | tee -a "$O/score.txt"
}
look pre
run rh e200 reset --halt
run load e200 run-ram "$HOME/etpu-probe/p210.vle.pre.bin" --at 0x4007b000 --entry 0x4007e000 --stop 0x4007e6ee --seconds 5.0 --swt-off
run st-a e200 etpu status --engine c
for ch in 0 2 4 5 6 9; do run ch$ch e200 etpu params $ch --engine c $NAMES; done
run crank5 e200 etpu params 0 --engine c $NAMES --count 5 --every 100
run raw2 e200 etpu params 2 --engine c
run st-b e200 etpu status --engine c
look loaded
run end e200 reset
look end
grep -h "(rc" "$O"/*.txt | sort | uniq -c
