#!/bin/bash
# Run 8 of ncf9.md: serve paced to run 7's process rate (SS), and long idle gaps between processes (I).
# Usage: ncf9h.sh DORY OUTDIR
D=$1
O=$2
PF="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 5000"
H=$(dirname "$0")
mkdir -p "$O"
for b in SS1:serve:150:0.35 I1:proc:12:5 SS2:serve:150:0.35 I2:proc:12:5; do
  IFS=: read name mode n pause <<< "$b"
  "$D" e200 reset --halt $PF --json > "$O/$name-rh.json" 2>&1
  python3 -I "$H/ncf9g.py" "$D" $mode $n "$O/$name.jsonl" $pause
  "$D" e200 status $PF --json > "$O/$name-status.json" 2>&1
  "$D" e200 reset $PF --json > "$O/$name-r.json" 2>&1
  sleep 1
done
"$D" e200 status $PF --json > "$O/stock-status.json" 2>&1
