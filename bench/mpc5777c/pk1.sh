#!/bin/bash
# errata-debug.md PK1 (G8060): `e200 poke` to PIT words with the fixed build, the old build as the control.
# Usage: pk1.sh DORY_NEW DORY_OLD OUTDIR
N=$1
OLD=$2
O=$3
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
mkdir -p "$O"
pk() { "$N" e200 nexus read $1 4 --json $P | jq -r '.result.words[0]'; }
for b in 1 2 3; do
  "$N" e200 reset $P > "$O/b$b-reset.txt" 2>&1
  sleep 1
  "$N" e200 halt $P > /dev/null 2>> "$O/b$b.err"
  echo "b$b stock MCR $(pk 0xC3FF0000) LDVAL $(pk 0xC3FF00F0)" >> "$O/pk1.txt"
  "$OLD" e200 poke 0xC3FF0000 0x1 $P > "$O/b$b-old.txt" 2>&1
  echo "b$b old poke MCR rc=$? nexus MCR $(pk 0xC3FF0000)" >> "$O/pk1.txt"
  "$N" e200 nexus write 0xC3FF0000 0x0 --no-readback $P > /dev/null 2>> "$O/b$b.err"
  "$N" e200 halt $P > /dev/null 2>> "$O/b$b.err"
  for w in 0xC3FF0000:0x1 0xC3FF00F0:0x12345678 0xC3FF00F8:0x0; do
    a=${w%:*}; v=${w#*:}
    "$N" e200 poke $a $v $P > "$O/b$b-new-$a.txt" 2>&1
    echo "b$b new poke $a $v rc=$? nexus $(pk $a)" >> "$O/pk1.txt"
  done
  "$N" e200 status $P > "$O/b$b-status.txt" 2>&1
  echo "b$b status rc=$? $(grep -o 'OSR [^ ]*.*' "$O/b$b-status.txt" | head -1)" >> "$O/pk1.txt"
  "$N" e200 poke 0xC3FF00F0 0x0 $P >> "$O/b$b.err" 2>&1
  "$N" e200 poke 0xC3FF0000 0x0 $P >> "$O/b$b.err" 2>&1
done
"$N" e200 reset $P > "$O/end-reset.txt" 2>&1
sleep 1
"$N" e200 status $P > "$O/end-status.txt" 2>&1
cat "$O/pk1.txt"
