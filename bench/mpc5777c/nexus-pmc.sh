#!/bin/bash
# The pre-registered checks in nexus-pmc.md, on bench-d9. Usage: nexus-pmc.sh DORY OUTDIR
D=$1
O=$2
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 5000"
BIN=$(dirname "$0")/nexus-loop.bin
VAR=0x40010100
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
  echo "$n $name rc=$rc $(jq -c '.json.error.message // empty' "$f" 2>/dev/null)"
}
for b in K1 K2 K3; do
  run $b-reset e200 reset --halt
  run $b-runram e200 run-ram "$BIN" --at 0x40010000 --swt-off
  sleep 0.5
  run $b-read0 e200 pmc
  run $b-p1 e200 pmc --events insns,stores,loads,taken --seconds 1 --word $VAR
  run $b-p2 e200 pmc --events cycles,insns,branches,int --seconds 1 --word $VAR
  run $b-nothing e200 pmc --events 0 --seconds 1 --word $VAR
  run $b-read1 e200 pmc
done
run stock-reset e200 reset
sleep 1
run stock-pmc e200 pmc --events insns,cycles --seconds 1
run stock-count e200 count --insns --seconds 1
run stock-status e200 status
