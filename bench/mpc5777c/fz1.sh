#!/bin/bash
# freeze.md FZ1, 3 boots. Usage: fz1.sh DORY OUTDIR
D=$1; O=$2; H=$(dirname "$0")
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
mkdir -p "$O"
for b in 1 2 3; do
  "$D" e200 reset --halt $P > "$O/b$b-rh.txt" 2>&1
  "$D" e200 run-ram "$H/nexus-loop.bin" --at 0x40010000 --swt-off $P > "$O/b$b-load.txt" 2>&1
  python3 "$H/fz1.py" "$D" "$O" $b || echo "boot $b: fz1.py stopped"
done
"$D" e200 reset $P > "$O/end-reset.txt" 2>&1
sleep 1
"$D" e200 status $P | tee "$O/end-status.txt"
