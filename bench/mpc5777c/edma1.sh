#!/bin/bash
# edma.md run E1: e200 edma after H's P66 (halted, then spinning at done) and on the stock image. Usage: edma1.sh DORY OUTDIR
D=$1
O=$2
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
mkdir -p "$O"
n=0
run() {
  local name=$1; shift
  n=$((n + 1))
  local f=$(printf "%s/%03d-%s" "$O" $n "$name")
  timeout 60 "$D" "$@" $P > "$f.txt" 2> "$f.err"
  echo "$n $name rc=$?"
  cat "$f.txt"
}
for b in 1 2 3; do
  run b$b-rh e200 reset --halt
  run b$b-p66 e200 run-ram ~/h-probe/p66.vle.bin --at 0x4007e000 --entry 0x4007e000 --stop 0x4007e51a --seconds 5 --swt-off
  run b$b-edma-h e200 edma --instance A
  run b$b-edma-hj e200 edma --instance A --json
  run b$b-block e200 peek 0x4007e800 88
  run b$b-go e200 go
  run b$b-edma-r e200 edma --instance A
  run b$b-edma-rj e200 edma --instance A --json
  run b$b-st e200 status
  run b$b-rst e200 reset
  sleep 1
  run b$b-stock e200 edma
  run b$b-stock-j e200 edma --json
  run b$b-st2 e200 status
done
