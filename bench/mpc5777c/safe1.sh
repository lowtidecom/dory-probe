#!/bin/bash
# safety.md run SF1: e200 safety on stock, C's S6r1 and S6r3c. Usage: safe1.sh DORY OUTDIR
D=$1
O=$2
S="--probe 1C3EB85637B5D9F5 --tap-enable GP8"
mkdir -p "$O"
n=0
run() {
  local name=$1 k=$2; shift 2
  n=$((n + 1))
  local f=$(printf "%s/%03d-%s" "$O" $n "$name")
  timeout 60 "$D" "$@" $S --khz $k > "$f.txt" 2> "$f.err"
  echo "$n $name rc=$?"
  cat "$f.txt"
}
for b in 1 2 3; do
  run b$b-sa-rst 5000 e200 reset
  sleep 1
  run b$b-sa 5000 e200 safety
  run b$b-sa-json 5000 e200 safety --json
  for img in s6r1 s6r3c; do
    run b$b-$img-rh 6000 e200 reset --halt
    run b$b-$img-load 6000 e200 run-ram /tmp/m77c_$img.bin --at 0x40000000
    sleep 25
    run b$b-$img 6000 e200 safety
    run b$b-$img-json 6000 e200 safety --json
    run b$b-$img-log 6000 e200 peek 0x40040000 67
  done
  run b$b-end 6000 e200 reset
  sleep 1
  run b$b-st 5000 e200 status
done
