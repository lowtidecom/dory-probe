#!/bin/bash
# The pre-registered checks in nexus-bus.md, on bench-d9. Usage: nexus-bus.sh DORY OUTDIR
D=$1
O=$2
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 5000"
BIN=$(dirname "$0")/edma-loop.bin
SRC=0x40010200
DST=0x40010300
CNT=0x40010400
W="--seconds 2 --every-ms 10"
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
mem() { run "$1" e200 nexus read 0x40010300 0x108; }
for b in K1 K2 K3; do
  run $b-reset e200 reset --halt
  run $b-runram e200 run-ram "$BIN" --at 0x40010000 --swt-off
  sleep 0.5
  mem $b-m0
  run $b-es e200 nexus read 0xFFF44000 8
  sleep 1
  mem $b-m1
  run $b-b1 e200 nexus bus-watch $DST --client nxdm --write $W
  run $b-c-other e200 nexus bus-watch 0x40010380 --client nxdm --write $W
  run $b-c-read e200 nexus bus-watch $DST --client nxdm --read $W
  run $b-c-count e200 nexus bus-watch $CNT --client nxdm --write $W
  run $b-c-b e200 nexus bus-watch $DST --client nxdm-b --write $W
  run $b-c-sipi e200 nexus bus-watch $DST --client sipi --write $W
  run $b-b2 e200 nexus bus-watch $SRC --client nxdm --read $W
  run $b-halt e200 halt
  run $b-c-halted e200 nexus bus-watch $SRC --client nxdm --read $W
  run $b-go e200 go
  mem $b-m2
  sleep 1
  mem $b-m3
done
run stock-reset e200 reset
sleep 1
run stock-watch e200 nexus bus-watch 0x400011B4 --client nxdm $W
run stock-status e200 status
run stock-pcfifo e200 pcfifo
