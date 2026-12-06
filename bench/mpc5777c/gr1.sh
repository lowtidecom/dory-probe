#!/bin/bash
# core1-nohalt.md N9/N10: gdb on a read-only Core1 gdbserver, then the halting one as the control. Usage: gr1.sh DORY OUTDIR [--fake]
D=$1
O=$2
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
[ "$3" = "--fake" ] && P="--fake e200z7 --khz 1000"
H=$(dirname "$0")
L=$H/dual-loop.bin
mkdir -p "$O"
n=0
run() {
  local name=$1; shift
  n=$((n + 1))
  local f=$(printf "%s/%03d-%s" "$O" $n "$name")
  { echo "\$ dory $* $P"; timeout 120 "$D" "$@" $P; echo "(rc $?)"; } > "$f.txt" 2>&1
}
look() {
  local tag=$1
  "$D" e200 safety --json $P > "$O/$tag-safety.json" 2>/dev/null
  local s1=$(jq -r '.result.fccu.ncf_s[1]' "$O/$tag-safety.json")
  local a=$("$D" e200 nexus read 0x40010208 4 --json $P 2>/dev/null | jq -r '.result.words[0]')
  sleep 0.1
  local b=$("$D" e200 nexus read 0x40010208 4 --json $P 2>/dev/null | jq -r '.result.words[0]')
  local bit=$(( (s1 >> 10) & 1 ))
  echo "$tag NCF_S1 $s1 ncf42 $bit X1 $a $b" | tee -a "$O/score.txt"
}
gdbrun() { # gdbrun TAG GDBSCRIPT SERVER-ARGS..
  local tag=$1 g=$2; shift 2
  n=$((n + 1))
  local s=$(printf "%s/%03d-%s" "$O" $n "$tag")
  "$D" e200 gdbserver --port 3333 --log "$@" $P --json > "$s.json" 2> "$s.err" &
  local pid=$!
  for i in $(seq 1 100); do grep -q "gdbserver on" "$s.err" && break; sleep 0.1; done
  timeout 120 gdb-multiarch -batch -nx -x "$g" > "$s-gdb.txt" 2>&1
  echo "$tag gdb rc=$?" | tee -a "$O/score.txt"
  wait $pid
  echo "$tag server rc=$? $(jq -c '{ok, read_only: .result.read_only, cores: .result.cores, err: .error.message}' "$s.json")" | tee -a "$O/score.txt"
  grep -h "^\$\|^refused\|NOT REFUSED\|<unavailable>\|core 1: OSR" "$s-gdb.txt" | sed "s/^/$tag   /" | tee -a "$O/score.txt"
}
for b in 1 2 3; do
  run b$b-rh e200 reset --halt
  run b$b-load e200 run-ram "$L" --at 0x40010000 --swt-off
  sleep 0.5
  look b$b-start
  gdbrun b$b-N9 "$H/gr1.gdb" --cpu 1
  look b$b-N9
  gdbrun b$b-N10 "$H/gr1c.gdb" --cpu 1 --allow-ncf42
  look b$b-N10
  echo >> "$O/score.txt"
done
run end-reset e200 reset
sleep 1
run end-status e200 status
grep -h "(rc" "$O"/*.txt | sort | uniq -c
