#!/bin/bash
# ecc.md run X1: flash ECC errors made on purpose in Large 1, then read. Usage: ecc1.sh DORY OUTDIR STOCK.bin
D=$1
O=$2
S=$3
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
A=0x00840100
mkdir -p "$O"
n=0
inj() {
  local name=$1 first=$2 second=$3
  n=$((n + 1))
  local f=$(printf "%s/%03d-%s" "$O" $n "$name-erase")
  timeout 120 "$D" flash erase 0x00840000 $P > "$f.txt" 2> "$f.err"; echo "$n $name-erase rc=$?"
  n=$((n + 1))
  f=$(printf "%s/%03d-%s" "$O" $n "$name")
  timeout 120 "$D" e200 ecc-inject $A --first $first --second $second $P --json > "$f.json" 2> "$f.err"; echo "$n $name rc=$?"
}
for b in 1 2 3; do
  n=$((n + 1)); f=$(printf "%s/%03d-b%s-rh" "$O" $n $b)
  timeout 60 "$D" e200 reset --halt $P > "$f.txt" 2> "$f.err"; echo "$n b$b-rh rc=$?"
  inj b$b-U  55555555_55555555 AAAAAAAA_AAAAAAAA
  for k in 1 2 3 4 5 6 7 8; do
    s=$(printf "FFFFFFFF_%08X" $(( 0xFFFFFFFE & ~(1 << k) )))
    inj b$b-S$k FFFFFFFF_FFFFFFFE $s
  done
  n=$((n + 1)); f=$(printf "%s/%03d-b%s-clean" "$O" $n $b)
  timeout 120 "$D" flash erase 0x00840000 $P > "$f.txt" 2> "$f.err"; echo "$n b$b-clean rc=$?"
  n=$((n + 1)); f=$(printf "%s/%03d-b%s-verify" "$O" $n $b)
  timeout 120 "$D" flash verify "$S" 0x00800000 $P > "$f.txt" 2> "$f.err"; echo "$n b$b-verify rc=$?"; head -2 "$f.txt"
  n=$((n + 1)); f=$(printf "%s/%03d-b%s-rst" "$O" $n $b)
  timeout 60 "$D" e200 reset $P > "$f.txt" 2> "$f.err"; echo "$n b$b-rst rc=$?"
  sleep 1
  n=$((n + 1)); f=$(printf "%s/%03d-b%s-safety" "$O" $n $b)
  timeout 60 "$D" e200 safety $P > "$f.txt" 2> "$f.err"; echo "$n b$b-safety rc=$?"; grep -E "FCCU|NCF|ERM" "$f.txt"
done
n=$((n + 1)); f=$(printf "%s/%03d-status" "$O" $n)
timeout 60 "$D" e200 status $P > "$f.txt" 2> "$f.err"; echo "$n status rc=$?"; cat "$f.txt"
