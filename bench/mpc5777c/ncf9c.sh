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
PN="--probe 1C3EB85637B5D9F5 --tap-enable GP8"
OLD=~/h-probe/dory-819cd22
runx() {  # runx NAME BINARY ARGS: no --khz (the clock check runs), as other sessions run it
  local name=$1; local bin=$2; shift 2
  n=$((n + 1))
  local f=$(printf "%s/%03d-%s.json" "$O" $n "$name")
  local t0=$(date +%s.%N)
  "$bin" "$@" $PN --json > "$f" 2> "$f.err"
  local rc=$?
  local t1=$(date +%s.%N)
  echo "$n $name rc=$rc t0=$t0 t1=$t1" >> "$O/times.txt"
  echo "$n $name rc=$rc $(jq -c '.error.message // empty' "$f" 2>/dev/null)"
}
for b in D1 D2 D3; do
  run $b-reset e200 reset --halt
  run $b-runram e200 run-ram "$BIN" --at 0x40010000 --swt-off
  sleep 2
  run $b-hb0 e200 nexus read 0x40010404 4
  for op in W Pr Q Ts O F; do
    for k in 1 2 3; do
      sleep 2
      case $op in
        W) run $b-W$k e200 nexus watch 0x00800000 --end 0x00FFFFFF --write --seconds 2 ;;
        Pr) run $b-Pr$k e200 profile --samples 200 ;;
        Q) runx $b-Q$k "$D" e200 status --rescan ;;
        Ts) runx $b-Ts$k "$D" tck-scan ;;
        O) runx $b-O$k "$OLD" e200 status ;;
        F) run $b-F$k e200 nexus write 0xC3F800DC 9 --no-readback ;;
      esac
    done
  done
  sleep 2
  run $b-hb1 e200 nexus read 0x40010404 4
  run $b-log e200 nexus read 0x40010400 0x210
done
# does the stock image clear NCF 9? a fake one under it, read 1 s, 6 s and 26 s after
for k in 1 2 3; do
  run E$k-reset e200 reset
  sleep 2
  run E$k-fake e200 nexus write 0xC3F800DC 9 --no-readback
  sleep 1
  ncf E$k-1s
  sleep 5
  ncf E$k-6s
  sleep 20
  ncf E$k-26s
done
run stock-reset e200 reset
sleep 1
run stock-status e200 status
