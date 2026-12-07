#!/bin/bash
# PL30 (N, list 30 item 3; DORY-NEXT open item 1, pacing): after G8775 a RECORD still costs ~21 us at 6000 kHz.
# A stamped build (diag30, never committed) splits send_frame_x for RECORDs into the tx_lock take, the copy into
# txb, and tx_all (TinyUSB's FIFO write), sent after DONE's 26 bytes; the diag host prints them.
# Pre-registered, before the run: tx_all is most of it (12-18 us a record: TinyUSB takes its own mutex and starts
# a packet each time the FIFO passes 64 bytes), the tx_lock take 1-4 us (uncontended FreeRTOS mutex), the copy
# under 1 us. The DAP command and the pass time as PL12 (125-130 us DAP, ~160 us a pass at 6000).
# Stock, no reset, nothing halted; 3 runs a clock. The whole run sits in one board-lock hold, so the diag firmware
# is never on the Dory outside it; 1926cf5 goes back at the end and is checked.
# Usage: pl30.sh DIAGHOST DIAG_UF2 OLD_UF2 OUTDIR
D=$1; UF2=$2; OLD=$3; O=$4
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8"
PT=~/rp2350/bin/picotool
mkdir -p "$O"
ex() { echo "\$ dory $*" | tee -a "$O/$T.txt"; "$D" "$@" $P 2>&1 | tee -a "$O/$T.txt"; echo "(rc ${PIPESTATUS[0]})" | tee -a "$O/$T.txt"; }
flash() {
  "$D" bootsel --probe 1C3EB85637B5D9F5 --json; echo
  for i in $(seq 1 20); do $PT info --ser 1C3EB85637B5D9F5 >/dev/null 2>&1 && break; sleep 0.5; done
  $PT load -v -x "$1" --ser 1C3EB85637B5D9F5
  for i in $(seq 1 30); do "$D" info --probe 1C3EB85637B5D9F5 --json >/dev/null 2>&1 && return 0; sleep 0.5; done
  return 1
}
T=before; ex info; ex e200 safety --khz 6000
T=flash; flash "$UF2" > "$O/flash.txt" 2>&1 || echo "diag didn't come up" | tee -a "$O/flash.txt"
T=diag
ex info
for k in 6000 1500; do for r in 1 2 3; do ex e200 profile --samples 4000 --gap-ms 0 --khz $k; done; done
T=flashback; flash "$OLD" > "$O/flashback.txt" 2>&1 || echo "1926cf5 didn't come up" | tee -a "$O/flashback.txt"
T=after; ex info; ex e200 safety --khz 6000; ex e200 status --khz 6000
