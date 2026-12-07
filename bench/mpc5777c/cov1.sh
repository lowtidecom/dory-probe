#!/bin/bash
# coverage.md run C1: e200 coverage on C's devb_dual (with a stepped start-up trace) and on the stock image.
# Usage: cov1.sh DORY OUTDIR COVDIR (COVDIR: devb_dual.elf/.bin, dd-walk.json, devb-stock2.elf, stock2-walk.json)
D=$1
O=$2
C=$3
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
mkdir -p "$O"
n=0
run() {
  local name=$1; shift
  n=$((n + 1))
  local f=$(printf "%s/%03d-%s" "$O" $n "$name")
  timeout 300 "$D" "$@" $P > "$f.txt" 2> "$f.err"
  echo "$n $name rc=$?"
  head -60 "$f.txt"
}
# PART=dd or stock runs one half (the stock walk took longer than the devb_dual half's wait)
for b in 1 2 3; do
  if [ "${PART:-dd}" != stock ]; then
  run b$b-trace e200 trace $C/devb_dual.bin --at 0x40000000 --entry 0x40000004 --steps 2000 --out $O/b$b-trace.json
  run b$b-rh e200 reset --halt
  run b$b-load e200 run-ram $C/devb_dual.bin --at 0x40000000
  run b$b-dd e200 coverage --seconds 20 --elf $C/devb_dual.elf --walk $C/dd-walk.json --trace $O/b$b-trace.json
  run b$b-dd-j e200 coverage --seconds 5 --elf $C/devb_dual.elf --walk $C/dd-walk.json --json
  run b$b-dd-peek e200 peek 0x40040000 4
  fi
  run b$b-rst e200 reset
  sleep 1
  [ "${PART:-dd}" = dd ] && continue
  run b$b-stock e200 coverage --seconds 20 --elf $C/devb-stock2.elf --walk $C/stock2-walk.json
  run b$b-stock-j e200 coverage --seconds 20 --elf $C/devb-stock2.elf --walk $C/stock2-walk.json --json
  run b$b-st e200 status
done
