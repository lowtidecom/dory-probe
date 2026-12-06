#!/bin/bash
# soak.md's control at the end, then the stock image back. Usage: soak-end.sh DORY OUTDIR
D=$1
O=$2/end
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 5000"
mkdir -p "$O"
n=0
run() {
  local name=$1; shift
  n=$((n + 1))
  "$D" "$@" $P --json > "$O/$(printf %02d $n)-$name.json" 2> "$O/$(printf %02d $n)-$name.err"
  echo "$name $?" >> "$O/rc.txt"
}
run status1 e200 status --cpu 1
run halt1 e200 halt --cpu 1
run op10 e200 nexus write 0xC3F80000 0xA --no-readback
run ncf e200 nexus read 0xC3F80080 16
run reset e200 reset
sleep 1
run status e200 status
run pcfifo e200 pcfifo
