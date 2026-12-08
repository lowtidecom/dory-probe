#!/bin/bash
# N, thirty-third list item 3 (DV33, pre-registered 2026-12-07): `e200 watchpoint --value` on Core0's DAC1 + DVC1, on
# dual-loop.bin (Core0 counts X0 0x4001_0200 up by one a pass, ~1M a second over the probe; Core1 counts X1 0x4001_0208).
# Predictions, each pass:
#   V1 hit: a value 0x200000 ahead of X0 (~2 s) --> halts inside 8 s, DAC1W, X0 reads exactly that value
#   V2 control: X0 - 1 at the time (a full 32-bit wrap away, ~70 min) --> no halt in 4 s
#   V3 after clear: a plain write watchpoint on X0 --> halts at once (the compare went with the clear)
# Core1 is never halted: NCF 42 0 and X1 still moving at every look. Usage: dv33.sh DORY OUTDIR
D=$1
O=$2
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
H=$(dirname "$0")
mkdir -p "$O"
n=0
run() {
  local name=$1; shift
  n=$((n + 1))
  local f=$(printf "%s/%03d-%s" "$O" $n "$name")
  { echo "\$ dory $* $P"; timeout 120 "$D" "$@" $P; echo "(rc $?)"; } > "$f.txt" 2>&1
  echo "$name $(tail -1 "$f.txt") | $(grep -h "halted\|watchpoint\|no halt\|nothing\|DVC\|value" "$f.txt" | head -2 | tr '\n' ' ')" | tee -a "$O/score.txt"
}
x0() { "$D" e200 nexus read 0x40010200 4 --json $P 2>/dev/null | jq -r '.result.words[0]'; }
look() {
  local tag=$1
  "$D" e200 safety --json $P > "$O/$tag-safety.json" 2>/dev/null
  local s1=$(jq -r '.result.fccu.ncf_s[1]' "$O/$tag-safety.json")
  local a=$("$D" e200 nexus read 0x40010200 16 --json $P 2>/dev/null | jq -r '.result.words | join(" ")')
  sleep 0.2
  local b=$("$D" e200 nexus read 0x40010200 16 --json $P 2>/dev/null | jq -r '.result.words | join(" ")')
  echo "$tag ncf42 $(( (s1 >> 10) & 1 )) | X0 - X1 -: $a --> $b" | tee -a "$O/score.txt"
}
for b in 1 2 3; do
  run b$b-rh e200 reset --halt
  run b$b-load e200 run-ram "$H/dual-loop.bin" --at 0x40010000 --swt-off
  sleep 0.5
  look b$b-start
  a=$(x0); v=$(printf "0x%08x" $(( (a + 0x200000) & 0xFFFFFFFF )))
  echo "b$b V1 X0 $a value $v" | tee -a "$O/score.txt"
  run b$b-v1 e200 watchpoint 0x40010200 --write --value $v
  run b$b-v1wait e200 wait --seconds 8
  echo "b$b V1 X0 at the halt $(x0) (want $v)" | tee -a "$O/score.txt"
  look b$b-v1
  run b$b-v1clr e200 clear
  run b$b-v1go e200 go
  sleep 0.3
  a=$(x0); v=$(printf "0x%08x" $(( (a - 1) & 0xFFFFFFFF )))
  echo "b$b V2 X0 $a value $v" | tee -a "$O/score.txt"
  run b$b-v2 e200 watchpoint 0x40010200 --write --value $v
  run b$b-v2wait e200 wait --seconds 4
  run b$b-v2clr e200 clear
  look b$b-v2
  run b$b-v3 e200 watchpoint 0x40010200 --write
  run b$b-v3wait e200 wait --seconds 2
  echo "b$b V3 X0 at the halt $(x0)" | tee -a "$O/score.txt"
  run b$b-v3clr e200 clear
  look b$b-v3
  run b$b-end e200 reset
  echo >> "$O/score.txt"
done
grep -h "(rc" "$O"/*.txt | sort | uniq -c
