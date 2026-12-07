#!/bin/bash
# core1-nohalt.md N11/N12: one gdb session for both cores (Core1 read-only), then the halting two-core one as the
# control. Usage: gr2.sh DORY OUTDIR
D=$1
O=$2
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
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
word() { "$D" e200 nexus read $1 4 --json $P 2>/dev/null | jq -r '.result.words[0]'; }
look() {
  local tag=$1
  "$D" e200 safety --json $P > "$O/$tag-safety.json" 2>/dev/null
  local s1=$(jq -r '.result.fccu.ncf_s[1]' "$O/$tag-safety.json")
  local a0=$(word 0x40010200) a1=$(word 0x40010208)
  sleep 0.1
  local b0=$(word 0x40010200) b1=$(word 0x40010208)
  echo "$tag NCF_S1 $s1 ncf42 $(( (s1 >> 10) & 1 )) X0 $a0 $b0 X1 $a1 $b1" | tee -a "$O/score.txt"
}
gdbrun() { # gdbrun TAG GDBSCRIPT SERVER-ARGS..
  local tag=$1 g=$2; shift 2
  n=$((n + 1))
  local s=$(printf "%s/%03d-%s" "$O" $n "$tag")
  "$D" e200 gdbserver --port 3333 --log "$@" $P --json > "$s.json" 2> "$s.err" &
  local pid=$!
  for i in $(seq 1 100); do grep -q "gdbserver on" "$s.err" && break; sleep 0.1; done
  grep -h "gdbserver on" "$s.err" | sed "s/^/$tag   /" | tee -a "$O/score.txt"
  timeout 120 gdb-multiarch -batch -nx -x "$g" > "$s-gdb.txt" 2>&1
  echo "$tag gdb rc=$?" | tee -a "$O/score.txt"
  wait $pid
  echo "$tag server rc=$? $(jq -c '{ok, cores: .result.cores, core1: .result.core1, err: .error.message}' "$s.json")" | tee -a "$O/score.txt"
  grep -h "^\$\|^==\|refused\|<unavailable>\|core 1: OSR\|core 0: OSR\|^\*\? *[12] *Thread\|Breakpoint 1,\|0x5a5a1234" "$s-gdb.txt" | sed "s/^/$tag   /" | tee -a "$O/score.txt"
}
for b in 1 2 3; do
  run b$b-rh e200 reset --halt
  run b$b-load e200 run-ram "$L" --at 0x40010000 --swt-off
  sleep 0.5
  look b$b-start
  gdbrun b$b-N11 "$H/gr2.gdb"
  look b$b-N11
  gdbrun b$b-N12 "$H/gr1c.gdb" --allow-ncf42
  look b$b-N12
  echo >> "$O/score.txt"
done
run end-reset e200 reset
sleep 1
run end-status e200 status
grep -h "(rc" "$O"/*.txt | sort | uniq -c
