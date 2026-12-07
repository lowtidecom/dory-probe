#!/bin/bash
# gdb-z7.md GW2: gdb range watchpoints on the stock image, 3 boots. Scored from the server's stop replies.
# Usage: gw2.sh DORY OUTDIR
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
for b in 1 2 3; do
  run b$b-reset e200 reset
  sleep 5
  n=$((n + 1))
  s=$(printf "%s/%03d-b%s-gw2" "$O" $n $b)
  "$D" e200 gdbserver --port 3333 --log $P --json > "$s.json" 2> "$s.err" &
  pid=$!
  for i in $(seq 1 100); do grep -q "gdbserver on" "$s.err" && break; sleep 0.1; done
  timeout 300 gdb-multiarch -batch -nx -x "$H/gw2.gdb" > "$s-gdb.txt" 2>&1
  echo "b$b gdb rc=$?" | tee -a "$O/score.txt"
  sleep 1
  kill $pid 2>/dev/null
  wait $pid
  echo "b$b server rc=$? $(jq -c '{ok, err: .error.message}' "$s.json" 2>/dev/null)" | tee -a "$O/score.txt"
  grep -h "^==" "$s-gdb.txt" | sed "s/^/b$b   /" | tee -a "$O/score.txt"
  echo "b$b   Z packets: $(grep -o '<- [Zz][234],[0-9a-f]*,[0-9a-f]*' "$s.err" | sort | uniq -c | tr '\n' ';')" | tee -a "$O/score.txt"
  echo "b$b   stop replies: $(grep -o '\-> T05[a-z]*:[0-9a-f]*' "$s.err" | sort | uniq -c | tr '\n' ';')" | tee -a "$O/score.txt"
  run b$b-clear e200 clear
  run b$b-status e200 status
  grep -q DEBUG "$(printf "%s/%03d-b%s-status.txt" "$O" $n $b)" && run b$b-go e200 go
  run b$b-safety e200 safety
  echo >> "$O/score.txt"
done
run end-reset e200 reset
sleep 2
run end-status e200 status
cat "$(printf "%s/%03d-end-status.txt" "$O" $n)"
grep -h "(rc" "$O"/*.txt | sort | uniq -c
