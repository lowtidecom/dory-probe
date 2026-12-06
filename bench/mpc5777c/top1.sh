#!/bin/bash
# top.md T0-T2. Usage: top1.sh DORY OUTDIR
D=$1
O=$2
B=$(dirname "$0")
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 5000"
mkdir -p "$O"
n=0
run() {
  local name=$1; shift
  n=$((n + 1))
  local f=$(printf "%s/%03d-%s.json" "$O" $n "$name")
  timeout 120 "$D" "$@" $P --json > "$f" 2> "$f.err"
  echo "$n $name rc=$? $(jq -c '.result.words // .result.etpu_a // .error.message // empty' "$f" 2>/dev/null | head -c 200)"
}
# T0
run t0-rh e200 reset --halt
run t0-run e200 run-ram ~/etpu-probe/p104.vle.bin --at 0x4007e000 --entry 0x4007e000 --stop 0x4007e472 --seconds 5.0 --swt-off
run t0-eh e200 etpu halt
run t0-es e200 etpu status
run t0-cpssr e200 nexus read 0xC3FC0280 4
run t0-cssr e200 nexus read 0xC3FC0290 4
run t0-idler e200 nexus read 0xC3FC0068 4
run t0-eg e200 etpu go
run t0-rst e200 reset
sleep 1
run t0-s-cpssr e200 nexus read 0xC3FC0280 4
run t0-s-cssr e200 nexus read 0xC3FC0290 4
for k in 1 2 3; do
  run t1-$k-rst e200 reset
  sleep 1
  run t1-$k-top e200 top --samples 500
  run t1-$k-st e200 status --both
  run t2-$k-rh e200 reset --halt
  run t2-$k-run e200 run-ram $B/dual-loop.bin --at 0x40010000 --swt-off
  sleep 0.5
  run t2-$k-op10a e200 nexus write 0xC3F80000 0xA --no-readback
  run t2-$k-ncfa e200 nexus read 0xC3F80080 8
  run t2-$k-xa e200 nexus read 0x40010200 16
  run t2-$k-top e200 top --samples 500
  run t2-$k-xb e200 nexus read 0x40010200 16
  run t2-$k-op10b e200 nexus write 0xC3F80000 0xA --no-readback
  run t2-$k-ncfb e200 nexus read 0xC3F80080 8
done
run stock e200 reset
sleep 1
run stock-st e200 status
