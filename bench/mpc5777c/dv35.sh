#!/bin/bash
# N, thirty-fifth list item 1 (DV35, pre-registered 2026-12-07): which instruction a DAC1W hit halts on, against
# DBSR's low bits (G8868: DV33's value hit halted one instruction late with DBSR 0x00040012, a plain hit on time
# with 0x00040010). Image dv35.bin (dv35.s): four stores of the pass count r3, each followed by different code.
# Store pcs (dv35.lst): SA 0x40010010 X0, SB 0x40010034 X1, SC 0x40010058 X2, SD 0x4001007c X3.
# Reading tried: DBSR bit 27 (0x10) = VLES (the event came from VLE code), bits 28-30 = DAC_OFST (how many
# instructions past the store the core went before halting), as e200z4-family cores lay them out.
# Predictions, every hit:
#   0x10 set (all of the image is VLE)
#   for SA/SB/SC, halt pc == store pc + 4 + 4 * ((DBSR >> 1) & 7)
#   for SD, offset 0 halts on the e_b (0x40010080), offset 1 on its target 0x40010084 (an offset counts
#     instructions run, not addresses)
#   plain watch: offset 0 everywhere (as DV33's plain hit); --value watch: offset 1 on SA (as DV33's), other
#     layouts not predicted; X at the halt == the value
# The mapping is refuted if any hit breaks the pc rule. Core1 is never started. Usage: dv35.sh DORY OUTDIR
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
  echo "$name $(tail -1 "$f.txt") | $(grep -h "halted at\|no halt\|nothing" "$f.txt" | head -1)" | tee -a "$O/score.txt"
}
rd() { "$D" e200 nexus read $1 4 --json $P 2>/dev/null | jq -r '.result.words[0]'; }
"$D" e200 safety --json $P > "$O/start-safety.json" 2>/dev/null
for b in 1 2 3; do
  run b$b-rh e200 reset --halt
  run b$b-load e200 run-ram "$H/dv35.bin" --at 0x40010000 --swt-off
  sleep 0.5
  for k in 0 1 2 3; do
    x=$(printf "0x%08x" $((0x40010200 + 8 * k)))
    run b$b-x$k-plain e200 watchpoint $x --write
    run b$b-x$k-plainwait e200 wait --seconds 3
    run b$b-x$k-plainclr e200 clear
    run b$b-x$k-plaingo e200 go
    a=$(rd $x); sleep 1; c=$(rd $x)
    r=$(( (c - a) & 0xFFFFFFFF )); [ $r -lt $((0x10000)) ] && r=$((0x10000))
    v=$(printf "0x%08x" $(( (c + 3 * r) & 0xFFFFFFFF )))
    echo "b$b x$k rate $r/s value $v" | tee -a "$O/score.txt"
    run b$b-x$k-value e200 watchpoint $x --write --value $v
    run b$b-x$k-valuewait e200 wait --seconds 15
    echo "b$b x$k X at the halt $(rd $x) (want $v)" | tee -a "$O/score.txt"
    run b$b-x$k-valueclr e200 clear
    run b$b-x$k-valuego e200 go
  done
  run b$b-end e200 reset
  echo >> "$O/score.txt"
done
"$D" e200 safety --json $P > "$O/end-safety.json" 2>/dev/null
grep -h "(rc" "$O"/*.txt | sort | uniq -c
# Run 2026-12-07 (nexus-runs/dv35-n35) took the version before the rate floor was fixed ("[: 0x10000: integer
# expected" in its log); every rate was over 0x10000, so the values were as meant.
