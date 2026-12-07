#!/bin/bash
# SOAK26 (G8767, coordinator 2026-12-07): an hour of the stream firmware (25c4318, G8478) on the stock image,
# `e200 top` and `safety --panel` taking turns (one probe can't serve both at once), every run kept.
# Amended after a 1000-sample trial at 13:5x, before the hour: on stock, top's eTPU_A read bus-errors (CSSR at
# 0xc3fc0290, RWCS 0x10000006) every time, so that one error is the baseline, not a stream error; Core1 is in reset.
# Pre-registered: zero errors. That is, every top run rc 0 with no warning, no Core0 read error, the eTPU error the
# same text each run, 2000 Core0 reads each and the hot PC 0x0081ab2e on top; every panel
# poll read (0 failed); no "wire error" or "clock halved" line on stderr; OSR 0x201 at the start and the end;
# the FCCU's state and NCF status the same in every panel poll as in the first.
# Retries: the host doesn't count G8760's busy reruns in its output, so only what stderr says is counted.
# Usage: soak26.sh DORY OUTDIR [SECONDS]
D=$1; O=$2; T=${3:-3600}
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
mkdir -p "$O"
"$D" info --probe 1C3EB85637B5D9F5 --json > "$O/info.json" 2>&1
"$D" e200 status $P > "$O/status-start.txt" 2>&1; echo "(rc $?)" >> "$O/status-start.txt"
s0=$(date +%s); n=0
while [ $(( $(date +%s) - s0 )) -lt "$T" ]; do
  n=$((n + 1)); k=$(printf %03d $n)
  echo "$(date -Is) top $k" >> "$O/log.txt"
  "$D" e200 top --samples 2000 --gap-ms 0 $P --json > "$O/top-$k.json" 2> "$O/top-$k.err"; echo "top $k rc $?" >> "$O/log.txt"
  echo "$(date -Is) panel $k" >> "$O/log.txt"
  "$D" e200 safety --panel --seconds 20 --interval-ms 1000 $P > "$O/panel-$k.txt" 2>&1; echo "panel $k rc $?" >> "$O/log.txt"
done
"$D" e200 status $P > "$O/status-end.txt" 2>&1; echo "(rc $?)" >> "$O/status-end.txt"
echo "done: $n rounds in $(( $(date +%s) - s0 )) s" >> "$O/log.txt"
