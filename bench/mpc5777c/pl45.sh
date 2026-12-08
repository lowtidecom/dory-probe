#!/bin/bash
# PL45 (N list 45, G9404; DORY-NEXT open item 1, pacing): after G8775 a RECORD costs ~21 us of a ~160 us PC FIFO
# pass at 6000 kHz, ~18 of it the tx_lock take and TinyUSB's FIFO write (PL30, G8861). The new firmware gathers a
# script's RECORDs in a buffer only the job touches (firmware/src/dory_txstage.h) and hands them to TinyUSB in one
# write under tx_lock when the next won't fit (2 KB), at DONE, before a wait, or once the oldest is 1 ms old; the
# hand-over's time counts in DONE's record split. Replies as before. No protocol change, DORY_OPS stays 2.
# Pre-registered, before the run:
#  - before (1926cf5, on the MPC Dory now): record ~21 us at 6000 and ~24 at 1500, DAP ~127/326 us, pass ~160 us;
#  - after: record 2-7 us a pass (a copy of ~1 us plus the hand-over shared by ~6 records); DAP unchanged (+-5 us);
#    a pass at 6000 ~140-150 us; 4000 samples in ~0.56-0.60 s (from 0.64);
#  - the same sample count, the same hot PC on top, every command rc 0, `top`, the audit and safety as before.
# If a record stays near 20 us, the per-record cost isn't the lock and FIFO write (then the frame header or the
# stamps; PL30's split would be wrong). If the new firmware doesn't come up, 1926cf5 goes back.
# Stock image, nothing halted, 3 runs a clock each side. The Dory stays on the new firmware if `after` is clean.
D=$1; O=$2; UF2=$3; OLD=$4
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8"
PT=~/rp2350/bin/picotool
mkdir -p "$O"
ex() { echo "\$ dory $*" | tee -a "$O/$T.txt"; "$D" "$@" $P 2>&1 | tee -a "$O/$T.txt"; echo "(rc ${PIPESTATUS[0]})" | tee -a "$O/$T.txt"; }
side() {
  ex info
  ex e200 status --khz 6000
  for k in 6000 1500; do for r in 1 2 3; do ex e200 profile --samples 4000 --gap-ms 0 --khz $k; done; done
  ex e200 top --samples 2000 --gap-ms 0 --khz 6000
  ex e200 audit --model "$HOME/dulse-hw-n33b" --khz 6000
  ex e200 safety --khz 6000
  ex e200 status --khz 6000
}
flash() {
  "$D" bootsel --probe 1C3EB85637B5D9F5 --json; echo
  for i in $(seq 1 20); do $PT info --ser 1C3EB85637B5D9F5 >/dev/null 2>&1 && break; sleep 0.5; done
  $PT load -v -x "$1" --ser 1C3EB85637B5D9F5
  for i in $(seq 1 30); do "$D" info --probe 1C3EB85637B5D9F5 --json >/dev/null 2>&1 && return 0; sleep 0.5; done
  return 1
}
T=before; side
T=flash; sha256sum "$UF2" "$OLD" > "$O/flash.txt"; flash "$UF2" >> "$O/flash.txt" 2>&1 || { echo "new firmware didn't come up: back to $OLD" | tee -a "$O/flash.txt"; flash "$OLD" >> "$O/flash.txt" 2>&1; }
T=after; side
grep -h "(rc" $O/*.txt | sort | uniq -c
