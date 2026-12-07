#!/bin/bash
# N, twenty-second list item 3: `e200 safety inject` on the DEVB, 3/3, with NCF 0 (TEMP_ERROR), which H's P274 faked
# to ALARM and back (G8009, M's fccu_ncf.toml "normal"). Each round from `reset --halt` (the stock image not running,
# as P274 ran from the reset vector, so nothing takes the alarm interrupt).
# Second pre-registration (run b). Run a (dory 55c6391) read Fault, not Alarm, and every second CONFIG didn't take;
# fccu-inject-diag.sh found why: a Nexus access costs Dory ~0.6 ms (the fake's batch 7.8 ms), so a CONFIG batch can
# outrun CFG_TO (4 ms; the registers then go to their reset values, CFG to 0x8, CFG_TO_STAT set) and no clear lands
# inside NCF_TO (~0.49 ms, held below FOSU_COUNT). Now OP1 to OP2 is unchecked words of the changed registers only.
# Pre-registered: --reaction alarm gives ALRM_STAT and NCF_S bit 0, then Fault with A2FF set (the alarm ran out before
# the clear), Normal after the clear, the five registers and FCCU_CFG as found, no CFG_TO_STAT, exit 0; --reaction
# none gives the bit only, STAT Normal, exit 0; no reset (SIU_RSR ERS as found); 42 --reaction alarm and irq are
# refused (exit 1 refused_by_policy, exit 2 usage) with nothing written.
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
