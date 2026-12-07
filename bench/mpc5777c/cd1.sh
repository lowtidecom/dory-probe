#!/bin/bash
# core1-nohalt.md CD1: Core1 read without a halt on a Dulse two-core image (devb_dual with N = 200,000,000),
# NCF 42 cleared by Dory once Core1 runs, then watched. Never halts Core1. Usage: cd1.sh DORY OUTDIR
D=$1
O=$2
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
L=$(dirname "$0")/devb_dual_long.bin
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
  local a=$("$D" e200 nexus read 0x40040000 16 --json $P 2>/dev/null | jq -r '.result.words | join(" ")')
  sleep 0.2
  local b=$("$D" e200 nexus read 0x40040000 16 --json $P 2>/dev/null | jq -r '.result.words | join(" ")')
  echo "$tag NCF_S1 $s1 ncf42 $(( (s1 >> 10) & 1 )) | COUNT STEPS0 STEPS1 DONE: $a --> $b" | tee -a "$O/score.txt"
}
for b in 1 2 3; do
  run b$b-rh e200 reset --halt
  run b$b-load e200 run-ram "$L" --at 0x40000000 --swt-off
  sleep 0.5
  look b$b-start
  run b$b-clear e200 safety --clear-ncf 42
  grep -h "^NCF 42" "$(printf "%s/%03d-b%s-clear.txt" "$O" $n $b)" | sed "s/^/b$b-clear /" | tee -a "$O/score.txt"
  sleep 2
  look b$b-C0
  run b$b-C1 e200 status --cpu 1; look b$b-C1
  run b$b-C2 e200 nexus read 0x40040000 16 --cpu 1; look b$b-C2
  run b$b-C3 e200 pcfifo --cpu 1; look b$b-C3
  run b$b-C4 e200 profile --cpu 1 --samples 500; look b$b-C4
  run b$b-C5 e200 top --samples 200; look b$b-C5
  run b$b-C6 e200 status --both; look b$b-C6
  run b$b-end e200 reset
  sleep 1
  run b$b-endst e200 status
done
grep -h "(rc" "$O"/*.txt | sort | uniq -c
