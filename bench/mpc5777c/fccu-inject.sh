#!/bin/bash
# N, twenty-second list item 3: `e200 safety inject` on the DEVB, 3/3, with NCF 0 (TEMP_ERROR), which H's P274 faked
# to ALARM and back (G8009, M's fccu_ncf.toml "normal"). Each round from `reset --halt` (the stock image not running,
# as P274 ran from the reset vector, so nothing takes the alarm interrupt). Pre-registered: --reaction alarm gives
# Alarm (STAT 2), ALRM_STAT and NCF_S bit 0, Normal after the clear, the five registers as found; --reaction none gives
# the bit only, STAT Normal; no reset (SIU_RSR as found), ERM untouched. The refusals (42 is set, irq) write nothing.
# The last `reset` (the pin) puts the FCCU and TRANS_LOCK back.
# Usage: fccu-inject.sh DORY OUTDIR
D=$1
O=$2
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
mkdir -p "$O"
n=0
ex() {
  n=$((n + 1))
  local f=$(printf "%s/%03d.txt" "$O" $n)
  { echo "\$ dory $*"; timeout 180 "$D" "$@" $P 2>&1; echo "(rc $?)"; } > "$f"
  cat "$f"; echo
}
for i in 1 2 3; do
  ex e200 reset --halt
  ex e200 safety
  ex e200 safety inject 0 --reaction alarm
  ex e200 safety inject 0 --reaction alarm --json
  ex e200 safety inject 0
  ex e200 safety
done
ex e200 safety inject 42 --reaction alarm
ex e200 safety inject 0 --reaction irq
ex e200 reset
sleep 1
ex e200 status
ex e200 safety
grep -h "(rc" "$O"/*.txt | sort | uniq -c
