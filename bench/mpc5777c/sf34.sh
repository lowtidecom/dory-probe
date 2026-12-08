#!/bin/bash
# N, thirty-fourth list item 1 (SF34, pre-registered 2026-12-07): the ECC report words in `e200 safety`, and
# `--watch --until-ncf`, read-only, nothing halted. Predictions:
#   stock: all six new blocks (FLEXCAN_A-D, ETPU_AB, ETPU_C) "not read: SIU_HLT1 ..." (IC33: stock halts them all);
#     no bus errors on any word
#   devb_dual: the FlexCAN blocks read (IC33 read their MECR there), each MECR 0x800c0080 (the SVD's reset value,
#     HANCEI_MSK/FANCEI_MSK as IC33 saw), RERRAR/RERRDR/RERRSYNR 0 (nothing has read FlexCAN RAM); the eTPU blocks
#     read, MECR and MESR 0 (no eTPU code); two reads alike
#   devb_dual `--watch --seconds 3 --until-ncf 5`: no change lines, "NCF 5 didn't latch"
#   `--until-ncf 42` on stock: "is set already" (NCF_S1 0xC00), didn't latch
#   NCF and RSR the same at the end as at the start; the core running throughout. Usage: sf34.sh DORY OUTDIR
D=$1
O=$2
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
  grep -h "^FLEXCAN\|^ETPU\|latch\|set already\|change lines\|bus error\|^lockstep\|NCF_S" "$f.txt" | sed 's/^/    /' | tee -a "$O/score.txt"
}
run stock-a e200 safety
run stock-b e200 safety
run stock-w42 e200 safety --watch --seconds 3 --until-ncf 42
run dual-rh e200 reset --halt
run dual-load e200 run-ram "$H/devb_dual_long.bin" --at 0x40000000 --swt-off
sleep 0.5
# as IC33: the halt sets NCF 42, cleared here so the watch starts from devb_dual's own NCFs
run dual-clear e200 safety --clear-ncf 42
run dual-a e200 safety
run dual-b e200 safety
run dual-w5 e200 safety --watch --seconds 3 --until-ncf 5
run end e200 reset
sleep 1
run end-safety e200 safety
grep -h "(rc" "$O"/*.txt | sort | uniq -c
