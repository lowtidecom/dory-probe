#!/bin/bash
# vle-dis.md run D1. Usage: dis1.sh DORY OUTDIR
D=$1
O=$2
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 5000"
mkdir -p "$O"
n=0
run() {
  local name=$1; shift
  n=$((n + 1))
  local f=$(printf "%s/%03d-%s" "$O" $n "$name")
  timeout 60 "$D" "$@" $P > "$f.txt" 2> "$f.err"
  echo "$n $name rc=$?"
  cat "$f.txt"
}
for k in 1 2 3; do
  run b$k-rst e200 reset
  sleep 1
  run b$k-dis e200 dis --count 8
  run b$k-booke e200 dis 0x0081ab2e --count 4 --booke
  run b$k-entry e200 dis 0x800400 --count 4
  run b$k-h e200 halt
  run b$k-dish e200 dis --count 4
  run b$k-g e200 go
  n=$((n + 1))
  s=$(printf "%s/%03d-b%d-server" "$O" $n $k)
  "$D" e200 gdbserver --port 3343 $P --json > "$s.json" 2> "$s.err" &
  pid=$!
  for i in $(seq 1 100); do grep -q "gdbserver on" "$s.err" && break; sleep 0.1; done
  timeout 60 gdb-multiarch -batch -nx -ex 'set endian big' -ex 'target remote :3343' -ex 'monitor dis' -ex detach > "$O/b$k-gdb.txt" 2>&1
  echo "$n b$k-gdb rc=$?"
  cat "$O/b$k-gdb.txt"
  wait $pid
  run b$k-st e200 status
done
