#!/bin/bash
# N, thirty-third list item 1 (IC33, pre-registered 2026-12-07): `e200 intc` on the board, reads only, nothing halted.
# Predictions. Stock (as the board stands): Core0 running; PSRs set only for what stock enables (some PIT/STM/SWT-like
# timer source at least, as it takes interrupts: G8061's interrupt frame at 0x4000_2FAC), each on Core0 (PRC_SEL 0) as
# Core1 is in reset; no PRC_SEL 2; no "PRI but not enabled" on a source whose block reads; the core still running
# after, no NCF new, RSR unchanged. devb_dual (MSR[EE] 0 on both, no INTC set up by the image): MCR 0, every PSR 0, no
# sources; Core1 never halted (NCF 42 clear). Twice each, the two reads the same apart from CPR (pushed and popped by
# interrupts). The control is IACKR/EOIR: never read, so CPR and pending interrupts behave as without the command.
# Usage: ic33.sh DORY OUTDIR HW
D=$1
O=$2
HW=$3
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
H=$(dirname "$0")
mkdir -p "$O"
n=0
run() {
  local name=$1; shift
  n=$((n + 1))
  local f=$(printf "%s/%03d-%s" "$O" $n "$name")
  { echo "\$ dory $* $P"; timeout 120 "$D" "$@" $P; echo "(rc $?)"; } > "$f.txt" 2>&1
  echo "$name $(tail -1 "$f.txt")" | tee -a "$O/score.txt"
}
look() {
  local tag=$1
  "$D" e200 safety --json $P > "$O/$tag-safety.json" 2>/dev/null
  echo "$tag ncf_s $(jq -c '.result.fccu.ncf_s' "$O/$tag-safety.json") rsr $(jq -r '.result.siu_rsr // .result.rsr // "?"' "$O/$tag-safety.json") | $("$D" e200 status $P 2>/dev/null | head -1)" | tee -a "$O/score.txt"
}
look stock-pre
run stock-a e200 intc --model "$HW"
run stock-b e200 intc --model "$HW"
"$D" e200 intc --model "$HW" --json $P > "$O/stock.json" 2>/dev/null
run stock-nomodel e200 intc
look stock-post
run dual-rh e200 reset --halt
run dual-load e200 run-ram "$H/devb_dual_long.bin" --at 0x40000000 --swt-off
sleep 0.5
run dual-clear e200 safety --clear-ncf 42
look dual-pre
run dual-a e200 intc --model "$HW"
run dual-b e200 intc --model "$HW"
"$D" e200 intc --model "$HW" --json $P > "$O/dual.json" 2>/dev/null
look dual-post
run end e200 reset
sleep 1
look end
