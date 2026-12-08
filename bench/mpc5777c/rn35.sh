#!/bin/bash
# N, thirty-fifth list (RN35, pre-registered 2026-12-08), two checks for H:
# 1. G8875: is NCF_S right with no OP10 before it (what `safety --timeline` reads)? `safety inject 0` now also reads
#    the bank raw after the fake and after the clear. Three rounds from `reset --halt`, as fccu-inject.sh (NCF 0,
#    TEMP_ERROR, H's P274), each with --reaction alarm and with none. Predicted: raw "set" after the fake and "clear"
#    after the clear every time, agreeing with the OP10 reads; if raw lags, the timeline has to say so (H).
# 2. G8874: `e200 results` on a block written by hand at RES 0x4007e800 with the core halted at the reset vector
#    (magic, id 0x999, status 1, spare 0, slots 0-5 = 0x999 0 7 0 0 0, as doublewords), named from bench/mpc5777c/
#    p999.s. Predicted: magic read, probe 0x999, status 1 (done), slot 0 "ran to the end" 0x999, slot 2 "the count /
#    the control" 7, three unnamed zero slots not listed; --count 3 --every 0: 0 changes.
# Every round ends with `e200 reset` (stock back). Usage: rn35.sh DORY OUTDIR
# Run 2026-12-08 (nexus-runs/rn35-n35): 1 failed 6 of 6, raw clear after the fake and set after the clear (the last
# OP10's snapshot); 2 as predicted.
D=$1
O=$2
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
H=$(dirname "$0")
mkdir -p "$O"
n=0
ex() {
  n=$((n + 1))
  local f=$(printf "%s/%03d.txt" "$O" $n)
  { echo "\$ dory $*"; timeout 180 "$D" "$@" $P 2>&1; echo "(rc $?)"; } > "$f"
  echo "$* | $(grep -h "read raw\|faked\|magic\|ran to the end\|the count\|changes\|unnamed\|(rc" "$f" | tr '\n' ' ')" | tee -a "$O/score.txt"
}
for i in 1 2 3; do
  ex e200 reset --halt
  ex e200 safety inject 0 --reaction alarm
  ex e200 safety inject 0
  ex e200 reset
done
ex e200 reset --halt
ex e200 nexus write 0x4007e800 0x48373737 0x999 1 0 0x999 0 7 0 0 0 0 0 --double
ex e200 results "$H/p999.s"
ex e200 results "$H/p999.s" --count 3 --every 0
ex e200 reset
