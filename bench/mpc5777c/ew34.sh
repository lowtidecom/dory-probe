#!/bin/bash
# N, thirty-fourth list item 2 (EW34, pre-registered 2026-12-07): `etpu params --globals` and `--watch` on m77-etpu's
# P210 (Set 2 on eTPU_C), in a slot m77-etpu gave. What to watch is m77-etpu's. Predictions:
#   FUEL ch2 --watch REAL_INJECTION_TIME,CPU_REAL_INJECTION_TIME,FUEL_SUM_OF_INJECTION_TIME, 2000 samples as fast as
#     the probe goes: moves about every 24 ms (one engine cycle at 5000 rpm, m77-etpu), at least one of the three; a
#     value the eTPU writes back unchanged can't show, so a pair that never moves is reported as such, not a failure
#     of the watch
#   SPARK ch5 --watch SPARK1_DWELL,SPARK2_DWELL,SPARK_MIN_DWELL,SPARK_MAX_DWELL, 2000 samples: no change (host-written once)
#   FUEL ch2 --globals: the FUEL and SPARK globals at SDM_C + offset, MIN_DWELL/MAX_DWELL nonzero
#   the engine running before and after, NCF the same at the start and the end, ended on stock
# Usage: ew34.sh DORY HEADERS OUTDIR
D=$1
N=$2
O=$3
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
mkdir -p "$O"
NAMES=""
for h in crank cam toothgen fuel spark knock_window; do NAMES="$NAMES --names $N/etpu_${h}_auto.h"; done
n=0
run() {
  local name=$1; shift
  n=$((n + 1))
  local f=$(printf "%s/%03d-%s" "$O" $n "$name")
  { echo "\$ dory $* $P"; timeout 120 "$D" "$@" $P; echo "(rc $?)"; } > "$f.txt" 2>&1
  echo "$name $(tail -1 "$f.txt") | $(grep -h "samples in\|running\|globals at\|DWELL  \|CnCR" "$f.txt" | head -4 | tr '\n' ' ')" | tee -a "$O/score.txt"
}
look() {
  "$D" e200 safety --json $P > "$O/$1-safety.json" 2>/dev/null
  echo "$1 ncf_s $(jq -c '.result.fccu.ncf_s' "$O/$1-safety.json")" | tee -a "$O/score.txt"
}
look pre
run rh e200 reset --halt
run load e200 run-ram "$HOME/etpu-probe/p210.vle.pre.bin" --at 0x4007b000 --entry 0x4007e000 --stop 0x4007e6ee --seconds 5.0 --swt-off
run st-a e200 etpu status --engine c
run fuel-watch e200 etpu params 2 --engine c $NAMES --watch REAL_INJECTION_TIME,CPU_REAL_INJECTION_TIME,FUEL_SUM_OF_INJECTION_TIME --count 2000 --every 0
"$D" e200 etpu params 2 --engine c $NAMES --watch REAL_INJECTION_TIME,CPU_REAL_INJECTION_TIME,FUEL_SUM_OF_INJECTION_TIME --count 2000 --every 0 --json $P > "$O/fuel-watch.json" 2>/dev/null
run spark-watch e200 etpu params 5 --engine c $NAMES --watch SPARK1_DWELL,SPARK2_DWELL,SPARK_MIN_DWELL,SPARK_MAX_DWELL --count 2000 --every 0
run fuel-globals e200 etpu params 2 --engine c $NAMES --globals
run st-b e200 etpu status --engine c
look loaded
run end e200 reset
look end
grep -h "(rc" "$O"/*.txt | sort | uniq -c
