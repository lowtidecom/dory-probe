#!/bin/bash
# Run G2 of gdb-z7.md. Usage: gdb2.sh DORY OUTDIR (gdb1.gdb beside this)
D=$1
O=$2
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 5000"
BIN=$(dirname "$0")/dual-loop.bin
G=$(dirname "$0")/gdb1.gdb
mkdir -p "$O"
n=0
run() {
  local name=$1; shift
  n=$((n + 1))
  local f=$(printf "%s/%03d-%s.json" "$O" $n "$name")
  "$D" "$@" $P --json > "$f" 2> "$f.err"
  echo "$n $name rc=$?"
}
for k in 1 2 3; do
  b=b$k
  run $b-reset e200 reset --halt
  run $b-runram e200 run-ram "$BIN" --at 0x40010000 --swt-off
  sleep 0.5
  run $b-x0 e200 nexus read 0x40010200 16
  n=$((n + 1))
  s=$(printf "%s/%03d-%s" "$O" $n "$b-server")
  "$D" e200 gdbserver --port 3333 --log $P --json > "$s.json" 2> "$s.err" &
  pid=$!
  for i in $(seq 1 100); do grep -q "gdbserver on" "$s.err" && break; sleep 0.1; done
  timeout 120 gdb-multiarch -batch -nx -x "$G" > "$O/$b-gdb.txt" 2>&1
  echo "$n $b-gdb rc=$?"
  wait $pid
  echo "$n $b-server rc=$?"
  sleep 0.5
  run $b-x1 e200 nexus read 0x40010200 16
  sleep 0.5
  run $b-x2 e200 nexus read 0x40010200 16
done
run stock-reset e200 reset
sleep 1
run stock-status e200 status
