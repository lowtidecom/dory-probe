#!/bin/bash
# gdb-z7.md GC2 (N, twenty-second list item 2): GC1 in non-stop (gc2.gdb). Core0 continued, interrupted, watched and
# stepped on its own while Core1 (read-only, thread 2) runs throughout; NCF 42 watched. Pre-registered: each Core0 stop
# arrives as a stop notification (the foreground watch and steps stop gdb, the background interrupt shows in the
# server log as vCont;t:1 then %Stop:T00), Core1 is never stopped (its interrupt does nothing,
# its step and write are refused, STEPS1 counts on while Core0 is halted), NCF 42 clear at every look, the server exit 0.
# Usage: gc2.sh DORY OUTDIR
D=$1
O=$2
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
H=$(dirname "$0")
L=$H/devb_dual_long.bin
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
  local a=$("$D" e200 nexus read 0x40040000 16 --json $P 2>/dev/null | jq -r '.result.words | join(" ")')
  sleep 0.2
  local b=$("$D" e200 nexus read 0x40040000 16 --json $P 2>/dev/null | jq -r '.result.words | join(" ")')
  echo "$tag NCF_S1 $s1 ncf42 $(( (s1 >> 10) & 1 )) | COUNT STEPS0 STEPS1 DONE: $a --> $b" | tee -a "$O/score.txt"
}
for b in 1 2 3; do
  run b$b-rh e200 reset --halt
  run b$b-load e200 run-ram "$L" --at 0x40000000 --swt-off
  sleep 0.5
  look b$b-start
  run b$b-clear e200 safety --clear-ncf 42
  grep -h "^NCF 42" "$(printf "%s/%03d-b%s-clear.txt" "$O" $n $b)" | sed "s/^/b$b-clear /" | tee -a "$O/score.txt"
  sleep 1
  look b$b-pre
  n=$((n + 1))
  s=$(printf "%s/%03d-b%s-gc2" "$O" $n $b)
  "$D" e200 gdbserver --port 3333 --log $P --json > "$s.json" 2> "$s.err" &
  pid=$!
  for i in $(seq 1 100); do grep -q "gdbserver on" "$s.err" && break; sleep 0.1; done
  timeout 120 gdb-multiarch -batch -nx -x "$H/gc2.gdb" > "$s-gdb.txt" 2>&1
  echo "b$b gdb rc=$?" | tee -a "$O/score.txt"
  wait $pid
  echo "b$b server rc=$? $(jq -c '{ok, cores: .result.cores, core1: .result.core1, err: .error.message}' "$s.json")" | tee -a "$O/score.txt"
  grep -h "^==\|^\$\|error\|NCF 42\|core [01]:\|Thread\|^0x4004\|watchpoint\|Hardware\|(running)\|^\* " "$s-gdb.txt" | sed "s/^/b$b   /" | tee -a "$O/score.txt"
  grep -a "<- vCont\|-> %Stop\|<- vStopped\|<- QNonStop\|<- ?" "$s.err" | tr -d '' | sed "s/^/b$b   server /" | tee -a "$O/score.txt"
  look b$b-after
  run b$b-end e200 reset
  sleep 1
  run b$b-endst e200 status
  echo >> "$O/score.txt"
done
grep -h "(rc" "$O"/*.txt | sort | uniq -c
