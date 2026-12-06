#!/bin/bash
# Run 7 of etpu-nexus.md. Usage: etpu7.sh DORY OUTDIR
D=$1
O=$2
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 5000"
mkdir -p "$O"
n=0
run() {
  local name=$1; shift
  n=$((n + 1))
  local f=$(printf "%s/%03d-%s.json" "$O" $n "$name")
  local t0=$(date +%s.%N)
  "$D" "$@" $P --json > "$f" 2> "$f.err"
  local rc=$?
  echo "$n $name rc=$rc t0=$t0 t1=$(date +%s.%N)" >> "$O/times.txt"
  echo "$n $name rc=$rc $(jq -c '.error.message // empty' "$f" 2>/dev/null)"
}
for k in 1 2 3; do
  b=p104-$k
  run $b-rh e200 reset --halt
  run $b-run e200 run-ram ~/etpu-probe/p104.vle.bin --at 0x4007e000 --entry 0x4007e000 --stop 0x4007e472 --seconds 5.0 --swt-off
  run $b-mcr0 e200 read 0xC3FC0000 4
  run $b-h e200 etpu halt
  run $b-r1 e200 etpu regs
  run $b-mcr1 e200 read 0xC3FC0000 4
  run $b-r2 e200 etpu regs
  run $b-r40 e200 etpu regs --cpba 0x40
  run $b-mcr2 e200 read 0xC3FC0000 4
  run $b-g e200 etpu go
  run $b-s2 e200 etpu status
done
run stock-reset e200 reset
sleep 1
run stock-status e200 status
