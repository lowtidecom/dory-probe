#!/bin/bash
# freeze.md FZ2, 3 boots of each set-up. Usage: fz2.sh DORY OUTDIR
D=$1; O=$2; H=$(dirname "$0")
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000 $FZ_EXTRA"
mkdir -p "$O"
boot() { "$D" e200 reset --halt $P > "$O/$1-rh.txt" 2>&1; "$D" e200 run-ram "$H/$2" --at 0x40010000 --swt-off $P > "$O/$1-load.txt" 2>&1; sleep 0.5; }
for b in 1 2 3; do
  boot b$b-A nexus-loop.bin; python3 "$H/fz2.py" "$D" "$O" "b$b-A" 0 || echo "b$b-A stopped"
  boot b$b-B dual-loop.bin;  python3 "$H/fz2.py" "$D" "$O" "b$b-B" 0 || echo "b$b-B stopped"
  boot b$b-C dual-loop.bin;  python3 "$H/fz2.py" "$D" "$O" "b$b-C" 1 || echo "b$b-C stopped"
done
"$D" e200 safety $P > "$O/end-safety.txt" 2>&1
"$D" e200 reset $P > "$O/end-reset.txt" 2>&1
sleep 1
"$D" e200 status $P | tee "$O/end-status.txt"
