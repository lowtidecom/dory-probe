#!/bin/bash
# N (PIR39, pre-registered 2026-12-08, G9174, C's Q-C16): Core0's PIR (SPR 286) on the stock image, Core0 halted by
# `reset --halt`, Core1 never touched (no --cpu 1, no --both). Prediction: 0x00000000 in all 3 rounds (Core1's 1 is
# P42/P196). Each round ends with `e200 reset` (stock image back). Usage: pir39.sh DORY OUTDIR
D=$1
O=$2
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
mkdir -p "$O"
n=0
ex() {
  n=$((n + 1))
  local f=$(printf "%s/%03d.txt" "$O" $n)
  { echo "\$ dory $*"; timeout 180 "$D" "$@" $P 2>&1; echo "(rc $?)"; } > "$f"
  echo "$* | $(grep -h "SPR\|reset\|(rc" "$f" | tr '\n' ' ')" | tee -a "$O/score.txt"
}
for i in 1 2 3; do
  ex e200 reset --halt
  ex e200 spr 286
  ex e200 reset
  echo >> "$O/score.txt"
done
