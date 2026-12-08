#!/bin/bash
# N, thirty-second list item 1 (WD32, pre-registered 2026-12-07): Core0's DACs from `e200 watchpoint` and from gdb,
# each with a control that must not trigger, on dual-loop.bin (Core0 stores X0 0x4001_0200 every pass and never loads
# it after the start; Core1 stores X1 0x4001_0208, which Core0's DACs must not see; 0x4001_0300 nobody touches).
# Core1 is never halted: NCF 42 and X1 checked at every look. Usage: wd32.sh DORY OUTDIR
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
  echo "$name rc $(tail -1 "$f.txt") | $(grep -h "halted\|watchpoint\|no halt\|nothing" "$f.txt" | head -2 | tr '\n' ' ')" | tee -a "$O/score.txt"
}
look() {
  local tag=$1
  "$D" e200 safety --json $P > "$O/$tag-safety.json" 2>/dev/null
  local s1=$(jq -r '.result.fccu.ncf_s[1]' "$O/$tag-safety.json")
  local a=$("$D" e200 nexus read 0x40010200 16 --json $P 2>/dev/null | jq -r '.result.words | join(" ")')
  sleep 0.2
  local b=$("$D" e200 nexus read 0x40010200 16 --json $P 2>/dev/null | jq -r '.result.words | join(" ")')
  echo "$tag ncf42 $(( (s1 >> 10) & 1 )) | X0 - X1 -: $a --> $b" | tee -a "$O/score.txt"
}
for b in 1 2 3; do
  run b$b-rh e200 reset --halt
  run b$b-load e200 run-ram "$H/dual-loop.bin" --at 0x40010000 --swt-off
  sleep 0.5
  look b$b-start
  # W1 hit: a write to X0
  run b$b-w1 e200 watchpoint 0x40010200 --write
  run b$b-w1wait e200 wait --seconds 2
  run b$b-w1clr e200 clear
  run b$b-w1go e200 go
  look b$b-w1
  # W2 control: a read of X0 (Core0 never loads it in loop0)
  run b$b-w2 e200 watchpoint 0x40010200 --read
  run b$b-w2wait e200 wait --seconds 2
  run b$b-w2clr e200 clear
  # W3 control: a write to X1 (Core1's store, not Core0's)
  run b$b-w3 e200 watchpoint 0x40010208 --write
  run b$b-w3wait e200 wait --seconds 2
  run b$b-w3clr e200 clear
  # W4 control: any access to a word nobody touches (no flag: run 1 gave both, which is refused)
  run b$b-w4 e200 watchpoint 0x40010300
  run b$b-w4wait e200 wait --seconds 2
  run b$b-w4clr e200 clear
  look b$b-cli
  n=$((n + 1))
  s=$(printf "%s/%03d-b%s-gdb" "$O" $n $b)
  "$D" e200 gdbserver --port 3333 --log $P --json > "$s.json" 2> "$s.err" &
  pid=$!
  for i in $(seq 1 100); do grep -q "gdbserver on" "$s.err" && break; sleep 0.1; done
  timeout 120 gdb-multiarch -batch -nx -x "$H/wd32.gdb" > "$s-gdb.txt" 2>&1
  echo "b$b gdb rc=$?" | tee -a "$O/score.txt"
  wait $pid
  echo "b$b server rc=$?" | tee -a "$O/score.txt"
  grep -h "^==" "$s-gdb.txt" | sed "s/^/b$b   /" | tee -a "$O/score.txt"
  look b$b-gdb
  run b$b-end e200 reset
  echo >> "$O/score.txt"
done
grep -h "(rc" "$O"/*.txt | sort | uniq -c
