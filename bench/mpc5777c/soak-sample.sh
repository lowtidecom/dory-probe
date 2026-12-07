#!/bin/bash
# One sample of soak.md. Usage: soak-sample.sh DORY OUTDIR K
D=$1
O=$2/$(printf "%02d" $3)
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 5000"
mkdir -p "$O"
n=0
run() {
  local name=$1; shift
  n=$((n + 1))
  "$D" "$@" $P --json > "$O/$(printf %02d $n)-$name.json" 2> "$O/$(printf %02d $n)-$name.err"
  echo "$name $?" >> "$O/rc.txt"
}
date +%s.%N > "$O/t.txt"
run status e200 status
run profile e200 profile --samples 200
run op10 e200 nexus write 0xC3F80000 0xA --no-readback
run ncf e200 nexus read 0xC3F80080 16
run stat e200 nexus read 0xC3F800C0 4
run erm-sr e200 nexus read 0xFFF60010 4
run erm-ear e200 nexus read 0xFFF60100 32
run watch e200 nexus watch 0x00800000 --end 0x00FFFFFF --write --seconds 5
