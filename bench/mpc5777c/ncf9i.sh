#!/bin/bash
# Run 9 of ncf9.md: run 7's P arm, three boots, on the PINDRIVE fix (firmware 2b756e6). Usage: ncf9i.sh DORY OUTDIR
D=$1
O=$2
PF="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 5000"
H=$(dirname "$0")
mkdir -p "$O"
"$D" info --probe 1C3EB85637B5D9F5 --json > "$O/info.json" 2>&1
for b in P1 P2 P3; do
  "$D" e200 reset --halt $PF --json > "$O/$b-rh.json" 2>&1
  python3 -I "$H/ncf9g.py" "$D" proc 150 "$O/$b.jsonl"
  "$D" e200 status $PF --json > "$O/$b-status.json" 2>&1
  "$D" e200 reset $PF --json > "$O/$b-r.json" 2>&1
  sleep 1
done
"$D" e200 status $PF --json > "$O/stock-status.json" 2>&1
