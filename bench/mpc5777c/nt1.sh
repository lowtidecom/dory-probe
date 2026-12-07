#!/bin/bash
# ncf-table.md NT1: `e200 safety --ncf-table` with M's fccu_ncf.toml on stock and on devb_dual with NCF 42 cleared. Usage: nt1.sh DORY OUTDIR
D=$1
O=$2
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
H=$(dirname "$0")
T=$H/fccu_ncf-64a9b99f.toml
mkdir -p "$O"
sha256sum "$T" | tee "$O/00-sha.txt"
for b in 1 2 3; do
  "$D" e200 reset $P > /dev/null; echo "b$b reset rc=$?"
  sleep 1
  "$D" e200 safety --ncf-table "$T" $P > "$O/b$b-stock.txt" 2>&1; echo "b$b stock rc=$?"; grep -A2 "^  NCF" "$O/b$b-stock.txt"
  "$D" e200 safety --ncf-table "$T" $P --json > "$O/b$b-stock.json" 2>&1; echo "b$b entries $(jq -r .result.ncf_table.entries "$O/b$b-stock.json") set $(jq -c '[.result.fccu.set[] | .ncf]' "$O/b$b-stock.json")"
  grep -c "the ledger calls it" "$O/b$b-stock.txt"
  "$D" e200 reset --halt $P > /dev/null; echo "b$b reset-halt rc=$?"
  "$D" e200 run-ram "$H/devb_dual_long.bin" --at 0x40000000 --swt-off $P > "$O/b$b-load.txt" 2>&1; echo "b$b run-ram rc=$?"
  sleep 0.5
  "$D" e200 safety --clear-ncf 42 $P | grep "^NCF 42"
  sleep 1
  "$D" e200 safety --ncf-table "$T" $P > "$O/b$b-dual.txt" 2>&1; echo "b$b dual rc=$?"; grep -A2 "^  NCF\|no NCF" "$O/b$b-dual.txt"
  "$D" e200 reset $P > /dev/null; echo "b$b end reset rc=$?"
  sleep 1
done
"$D" e200 status $P | tee "$O/end-status.txt"
