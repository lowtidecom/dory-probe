#!/bin/bash
# safety.md SF2 (thirteenth list item 2): `e200 safety` with the owner's wires on, and `e200 pins` over the wired pads.
# Read only. Usage: sf1.sh DORY OUTDIR
D=$1
O=$2
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
W=445,440,449,450,451,462,463,EMIOS14,SCKA,SINA,SOUTA,PCSA0,SCKC,SINC,SOUTC,PCSC0
mkdir -p "$O"
for b in 1 2 3; do
  "$D" e200 reset $P > "$O/b$b-reset.txt" 2>&1
  sleep 5
  "$D" e200 safety $P > "$O/b$b-safety.txt" 2>&1; echo "b$b safety rc=$?" >> "$O/sf2.txt"
  "$D" e200 safety --json $P > "$O/b$b-safety.json" 2>&1
  "$D" e200 pins $W $P > "$O/b$b-pins.txt" 2>&1; echo "b$b pins rc=$?" >> "$O/sf2.txt"
  "$D" e200 pins $W --json $P > "$O/b$b-pins.json" 2>&1
  "$D" e200 status $P >> "$O/sf2.txt" 2>&1
done
cat "$O/sf2.txt" "$O/b1-safety.txt" "$O/b1-pins.txt"
