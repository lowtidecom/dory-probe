#!/bin/bash
# Run 5 of nexus-cache.md: does a --view bypass read allocate a D-cache line? Usage: nexus-cache5.sh DORY OUTDIR
D=$1
O=$2
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 5000"
BIN=$(dirname "$0")/cache-view-cb.bin
V=0x400108A0
mkdir -p "$O"
n=0
run() {
  local name=$1; shift
  n=$((n + 1))
  local f=$(printf "%s/%03d-%s.json" "$O" $n "$name")
  "$D" "$@" $P --json > "$f" 2> "$f.err"
  echo "$n $name rc=$?"
}
for b in K1 K2 K3; do
  run $b-reset e200 reset --halt
  run $b-runram e200 run-ram "$BIN" --at 0x40010000 --swt-off
  sleep 0.5
  run $b-halt e200 halt
  # V8 first (Nexus doesn't allocate), then V7 on the same line
  run $b-v8-w1 e200 nexus write $V 0x33333333 --no-readback
  run $b-v8-n1 e200 peek $V --view nexus
  run $b-v8-w2 e200 nexus write $V 0x44444444 --no-readback
  run $b-v8-b2 e200 peek $V --view bypass
  run $b-v7-w1 e200 nexus write $V 0x11111111 --no-readback
  run $b-v7-b1 e200 peek $V --view bypass
  run $b-v7-w2 e200 nexus write $V 0x22222222 --no-readback
  run $b-v7-b2 e200 peek $V --view bypass
  run $b-v7-n2 e200 peek $V --view nexus
  # the control: U stops after a bypass read of it, the core's view of U keeps going
  run $b-u-b e200 peek 0x40010880 --view bypass
  run $b-go e200 go
  sleep 0.3
  run $b-u-n0 e200 peek 0x40010880 --view nexus
  sleep 0.3
  run $b-u-n1 e200 peek 0x40010880 --view nexus
  run $b-halt2 e200 halt
  run $b-regs e200 regs
  run $b-u-b2 e200 peek 0x40010880 --view bypass
  run $b-u-n2 e200 peek 0x40010880 --view nexus
done
run stock-reset e200 reset
sleep 1
run stock-pcfifo e200 pcfifo
