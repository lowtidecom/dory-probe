#!/bin/bash
# The pre-registered checks in nexus-reset.md, on bench-d9. Usage: nexus-reset.sh DORY OUTDIR
D=$1
O=$2
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 5000"
IDLE=0x0081AB2E
mkdir -p "$O"
n=0
run() {
  local name=$1; shift
  n=$((n + 1))
  local f=$(printf "%s/%03d-%s.json" "$O" $n "$name")
  local t0=$(date +%s.%N)
  "$D" "$@" $P --json > "$f" 2> "$f.err"
  local rc=$?
  local t1=$(date +%s.%N)
  echo "$n $name rc=$rc t0=$t0 t1=$t1" >> "$O/times.txt"
  echo "$n $name rc=$rc $(jq -c '.error.message // empty' "$f" 2>/dev/null)"
}
run rchw e200 nexus read 0x00800000 8
# R0
run R0-reset e200 reset --halt
run R0-break e200 break $IDLE
run R0-breaks e200 breaks
run R0-go e200 go
run R0-wait e200 wait --seconds 3
run R0-clear e200 clear
# R1 and its control
for b in R1a R1b R1c; do
  run $b-reset0 e200 reset --halt
  run $b-break e200 break $IDLE
  run $b-b1 e200 breaks
  run $b-reset1 e200 reset --halt
  run $b-b2 e200 breaks
  run $b-go e200 go
  run $b-wait e200 wait --seconds 3
  run $b-clear e200 clear
  run $b-creset e200 reset --halt
  run $b-cb e200 breaks
  run $b-cgo e200 go
  run $b-cwait e200 wait --seconds 3
done
# R2 and its control
for b in R2a R2b R2c; do
  run $b-entry e200 reset --halt --entry
  run $b-go e200 go
  sleep 0.5
  run $b-fifo e200 pcfifo
  run $b-plain e200 reset --halt
done
# the stock image back
run stock-clear e200 clear
run stock-reset e200 reset
sleep 1
run stock-status e200 status
run stock-pcfifo e200 pcfifo
