#!/bin/bash
# core1-nohalt.md: NCF 42 after each kind of Core1 access that doesn't halt it. Usage: ch1.sh DORY OUTDIR
D=$1
O=$2
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
L=$(dirname "$0")/dual-loop.bin
mkdir -p "$O"
n=0
run() {
  local name=$1; shift
  n=$((n + 1))
  local f=$(printf "%s/%03d-%s" "$O" $n "$name")
  { echo "\$ dory $* $P"; timeout 120 "$D" "$@" $P; echo "(rc $?)"; } > "$f.txt" 2>&1
}
look() {
  local tag=$1
  "$D" e200 safety --json $P > "$O/$tag-safety.json" 2>/dev/null
  local s1=$(jq -r '.result.fccu.ncf_s[1]' "$O/$tag-safety.json")
  local a=$("$D" e200 nexus read 0x40010208 4 --json $P 2>/dev/null | jq -r '.result.words[0]')
  sleep 0.1
  local b=$("$D" e200 nexus read 0x40010208 4 --json $P 2>/dev/null | jq -r '.result.words[0]')
  local bit=$(( (s1 >> 10) & 1 ))
  echo "$tag NCF_S1 $s1 ncf42 $bit X1 $a $b" | tee -a "$O/score.txt"
}
for b in 1 2 3; do
  run b$b-rh e200 reset --halt
  run b$b-load e200 run-ram "$L" --at 0x40010000 --swt-off
  sleep 0.5
  look b$b-start
  sleep 2
  look b$b-N0
  run b$b-N1 e200 status --cpu 1; look b$b-N1
  run b$b-N2 e200 nexus read 0x40010208 8 --cpu 1; look b$b-N2
  run b$b-N3 e200 pcfifo --cpu 1; look b$b-N3
  run b$b-N4 e200 profile --cpu 1 --samples 200; look b$b-N4
  run b$b-N5 e200 nexus watch 0x40010208 --write --seconds 1 --cpu 1; look b$b-N5
  run b$b-N6 e200 top --samples 50; look b$b-N6
  run b$b-N7h e200 halt --cpu 1
  run b$b-N7g e200 go --cpu 1; look b$b-N7
done
run end-reset e200 reset
sleep 1
run end-status e200 status
grep -h "(rc" "$O"/*.txt | sort | uniq -c
