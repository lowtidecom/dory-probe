#!/bin/bash
# The pre-registered G7399 bisect in ncf9.md, on bench-d9. Usage: ncf9.sh DORY OUTDIR
D=$1
O=$2
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 5000"
BIN=$(dirname "$0")/ncf9-mon.bin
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
mark() { echo "- $1 t=$(date +%s.%N)" >> "$O/times.txt"; }
FC=0xC3F80000
ncf() { run "$1-op10" e200 nexus write $FC 0xA --no-readback; run "$1-ncf" e200 nexus read 0xC3F80080 8; }
# the watcher's positive control: a fake NCF 9 (FCCU_NCFF code 9; NCF_E0 at reset 0x5040, so no reaction)
for b in B1 B2 B3; do
  run $b-reset e200 reset --halt
  run $b-ncfe e200 nexus read 0xC3F80094 4
  ncf $b-pre
  run $b-runram e200 run-ram "$BIN" --at 0x40010000 --swt-off
  sleep 2
  run $b-hb0 e200 nexus read 0x40010404 4
  for k in 1 2 3; do
    sleep 2
    run $b-F$k e200 nexus write 0xC3F800DC 9 --no-readback
  done
  sleep 2
  run $b-hb1 e200 nexus read 0x40010404 4
  run $b-log e200 nexus read 0x40010400 0x210
done
# resets, read from the host (no watcher can live through one), and whether the stock image clears NCF 9
for k in 1 2 3; do
  run C$k-rrun e200 reset
  sleep 1
  ncf C$k-rrun-1s
  sleep 5
  ncf C$k-rrun-6s
  sleep 20
  ncf C$k-rrun-26s
  run C$k-rhalt e200 reset --halt
  ncf C$k-rhalt
  sleep 5
  ncf C$k-rhalt-5s
done
run stock-reset e200 reset
sleep 1
run stock-status e200 status
