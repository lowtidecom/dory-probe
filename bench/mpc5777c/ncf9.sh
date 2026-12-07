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
for b in A1 A2 A3; do
  run $b-reset e200 reset --halt
  run $b-runram e200 run-ram "$BIN" --at 0x40010000 --swt-off
  sleep 2
  run $b-hb0 e200 nexus read 0x40010404 4
  for op in N S T R F P K H; do
    for k in 1 2 3; do
      sleep 2
      case $op in
        N) mark $b-N$k ;;
        S) run $b-S$k scan --jtag-only ;;
        T) run $b-T$k e200 status ;;
        R) run $b-R$k e200 nexus read 0x40010404 4 ;;
        F) run $b-F$k e200 pcfifo ;;
        P) run $b-P$k e200 status --both ;;
        K) run $b-K$k e200 peek 0x40010404 ;;
        H) run $b-H$k-halt e200 halt; sleep 1; run $b-H$k-go e200 go ;;
      esac
    done
  done
  sleep 2
  run $b-hb1 e200 nexus read 0x40010404 4
  run $b-log e200 nexus read 0x40010400 0x210
done
run stock-reset e200 reset
sleep 1
run stock-status e200 status
