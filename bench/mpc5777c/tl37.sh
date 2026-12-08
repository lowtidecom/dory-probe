#!/bin/bash
# N, thirty-seventh list (TL37, pre-registered 2026-12-08, G9168): does `--tlr` forget the OnCE's breakpoints, as
# its help says? DB36 found DBERC0 survives a --tlr (G9162): Dory's --tlr resets the JTAGC's TAP with the OnCE not
# selected. DBCR0's IAC enables (what `breaks` reads) should go the same way. Core halted by `reset --halt`, an IAC
# at the reset image's address range (nothing runs, the core stays halted). Predictions:
#   T1 `breaks` after `break 0x40010084`: "breakpoint ... 0x40010084"
#   T2 `breaks --tlr`: the same breakpoint still there (the help's "forgets" is wrong), and `breaks` after it too
#   T3 `clear` then `breaks`: none
# If T2 shows none, --tlr does reach DBCR0 and the help stands; DBERC0 and DBCR0 then reset differently.
# Three rounds. Usage: tl37.sh DORY OUTDIR
# Run 2026-12-08 (nexus-runs/tl37-n37, dory 4d4c157): T1-T3 as predicted 3 of 3. --tlr keeps IAC2 (and, DB36, DBERC0),
# so the help's "forgets the OnCE's breakpoints" was wrong; fixed.
D=$1
O=$2
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
mkdir -p "$O"
n=0
ex() {
  n=$((n + 1))
  local f=$(printf "%s/%03d.txt" "$O" $n)
  { echo "\$ dory $*"; timeout 180 "$D" "$@" $P 2>&1; echo "(rc $?)"; } > "$f"
  echo "$* | $(grep -h "breakpoint\|^none\|Test-Logic\|(rc" "$f" | tr '\n' ' ')" | tee -a "$O/score.txt"
}
for i in 1 2 3; do
  ex e200 reset --halt
  ex e200 break 0x40010084
  ex e200 breaks
  ex e200 breaks --tlr
  ex e200 breaks
  ex e200 clear
  ex e200 breaks
  ex e200 reset
  echo >> "$O/score.txt"
done
