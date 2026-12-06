#!/bin/bash
# Run 7 of ncf9.md: core halted, 150 NCF samples per boot, separate processes (P) or one serve session (S).
# Usage: ncf9g.sh DORY OUTDIR
D=$1
O=$2
PF="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 5000"
H=$(dirname "$0")
mkdir -p "$O"
for b in P1 S1 P2 S2; do
  "$D" e200 reset --halt $PF --json > "$O/$b-rh.json" 2>&1
  python3 -I "$H/ncf9g.py" "$D" $([ ${b:0:1} = P ] && echo proc || echo serve) 150 "$O/$b.jsonl"
  "$D" e200 status $PF --json > "$O/$b-status.json" 2>&1
  "$D" e200 reset $PF --json > "$O/$b-r.json" 2>&1
  sleep 1
done
"$D" e200 status $PF --json > "$O/stock-status.json" 2>&1
