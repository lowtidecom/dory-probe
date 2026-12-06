#!/bin/bash
# top.md T3. Usage: top3.sh DORY OUTDIR
D=$1
O=$2
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 5000"
mkdir -p "$O"
n=0
run() {
  local name=$1; shift
  n=$((n + 1))
  local f=$(printf "%s/%03d-%s.json" "$O" $n "$name")
  timeout 120 "$D" "$@" $P --json > "$f" 2> "$f.err"
  echo "$n $name rc=$? $(jq -c '.result.words // .result.data // .error.message // empty' "$f" 2>/dev/null | head -c 200)"
}
for k in 1 2 3; do
  run t3-$k-rh e200 reset --halt
  run t3-$k-run e200 run-ram ~/forN/sd/s6r1.bin --at 0x40000000 --swt-off
  sleep 2
  run t3-$k-stg0 e200 nexus read 0x40040100 4
  run t3-$k-st0 e200 nexus read 0x40040010 8
  run t3-$k-op10a e200 nexus write 0xC3F80000 0xA --no-readback
  run t3-$k-ncfa e200 nexus read 0xC3F80080 8
  run t3-$k-top e200 top --samples 500
  run t3-$k-stg1 e200 nexus read 0x40040100 4
  run t3-$k-st1 e200 nexus read 0x40040010 8
  run t3-$k-op10b e200 nexus write 0xC3F80000 0xA --no-readback
  run t3-$k-ncfb e200 nexus read 0xC3F80080 8
  run t3-$k-rst e200 reset
done
sleep 1
run stock e200 status
