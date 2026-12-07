#!/bin/bash
# gdb-z7.md GW1: gdb watch/rwatch/awatch on the stock image, 3 boots, with the CLI's DAC counts beside.
# Usage: gw1.sh DORY OUTDIR
D=$1
O=$2
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
H=$(dirname "$0")
mkdir -p "$O"
n=0
run() {
  local name=$1; shift
  n=$((n + 1))
  local f=$(printf "%s/%03d-%s" "$O" $n "$name")
  { echo "\$ dory $* $P"; timeout 120 "$D" "$@" $P; echo "(rc $?)"; } > "$f.txt" 2>&1
}
cnt() { "$D" e200 count --dac $1 --$2 --seconds 1 --json $P 2>/dev/null | jq -r '.result.count // .error.message'; }
for b in 1 2 3; do
  run b$b-reset e200 reset
  sleep 5
  echo "b$b counts in 1 s: FAC write $(cnt 0x40002FAC write) read $(cnt 0x40002FAC read); FB0 write $(cnt 0x40002FB0 write) read $(cnt 0x40002FB0 read); FA0 write $(cnt 0x40002FA0 write)" | tee -a "$O/score.txt"
  n=$((n + 1))
  s=$(printf "%s/%03d-b%s-gw1" "$O" $n $b)
  "$D" e200 gdbserver --port 3333 --log $P --json > "$s.json" 2> "$s.err" &
  pid=$!
  for i in $(seq 1 100); do grep -q "gdbserver on" "$s.err" && break; sleep 0.1; done
  timeout 180 gdb-multiarch -batch -nx -x "$H/gw1.gdb" > "$s-gdb.txt" 2>&1
  echo "b$b gdb rc=$?" | tee -a "$O/score.txt"
  sleep 1
  kill $pid 2>/dev/null
  wait $pid
  echo "b$b server rc=$? $(jq -c '{ok, err: .error.message}' "$s.json" 2>/dev/null)" | tee -a "$O/score.txt"
  grep -h "^==" "$s-gdb.txt" | sed "s/^/b$b   /" | tee -a "$O/score.txt"
  # whatever gdb left: no DAC set, the core running
  run b$b-clear e200 clear
  run b$b-status e200 status
  grep -q DEBUG "$(printf "%s/%03d-b%s-status.txt" "$O" $n $b)" && run b$b-go e200 go
  run b$b-pcfifo e200 pcfifo
  run b$b-safety e200 safety
  echo >> "$O/score.txt"
done
run end-reset e200 reset
sleep 2
run end-status e200 status
cat "$(printf "%s/%03d-end-status.txt" "$O" $n)"
grep -h "(rc" "$O"/*.txt | sort | uniq -c
