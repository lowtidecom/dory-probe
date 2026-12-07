#!/bin/bash
# gdb-z7.md GD3: gdb on the stock image, 3 boots. Usage: gd3.sh DORY OUTDIR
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
pcs() { "$D" e200 pcfifo --json $P 2>/dev/null | jq -c '[.result.targets[]?]' ; }
gdbrun() { # gdbrun TAG GDBSCRIPT SERVER-ARGS..
  local tag=$1 g=$2; shift 2
  n=$((n + 1))
  local s=$(printf "%s/%03d-%s" "$O" $n "$tag")
  "$D" e200 gdbserver --port 3333 --log "$@" $P --json > "$s.json" 2> "$s.err" &
  local pid=$!
  for i in $(seq 1 100); do grep -q "gdbserver on" "$s.err" && break; sleep 0.1; done
  timeout 120 gdb-multiarch -batch -nx -x "$g" > "$s-gdb.txt" 2>&1
  echo "$tag gdb rc=$?" | tee -a "$O/score.txt"
  sleep 1
  kill $pid 2>/dev/null
  wait $pid
  echo "$tag server rc=$? $(jq -c '{ok, cores: .result.cores, err: .error.message}' "$s.json" 2>/dev/null)" | tee -a "$O/score.txt"
}
for b in 1 2 3; do
  run b$b-reset e200 reset
  sleep 5
  run b$b-status0 e200 status
  run b$b-pcfifo0 e200 pcfifo
  gdbrun b$b-gd3 "$H/gd3.gdb"
  sleep 2
  run b$b-status1 e200 status
  run b$b-pcfifo1 e200 pcfifo
  run b$b-safety e200 safety
  gdbrun b$b-gd3c1 "$H/gd3c1.gdb" --cpu 1
  run b$b-status2 e200 status
  echo >> "$O/score.txt"
done
run end-reset e200 reset
sleep 2
run end-status e200 status
grep -h "(rc" "$O"/*.txt | sort | uniq -c
