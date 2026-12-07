#!/bin/bash
# PL12 (DORY-NEXT pacing, after G8478): the probe flushed USB after every RECORD frame, and a record cost a flat
# ~50 us of a 175 us pass at 6 MHz. The new firmware writes a frame into TinyUSB's FIFO in one go, in RAM, and
# leaves RECORDs unflushed (TinyUSB sends a packet once the FIFO passes 64 bytes; the rest goes at DONE, before a
# wait, or when 1 ms old). Replies are flushed as before. No protocol change, DORY_OPS stays 2.
# Pre-registered, before the run:
#  - before (the firmware on the MPC Dory now): record ~50 us, DAP ~125/323 us a pass at 6000/1500 kHz, as PL11d;
#  - after: record 5-15 us a pass; DAP command unchanged (+-5 us); a pass at 6000 ~135-150 us (from ~175);
#  - the same sample count, hot PC 0x0081ab2e on top, every command rc 0, `top` and the audit as before.
# If the record stays ~50 us, the flush wasn't the cost (then the FIFO write or the mutex is; a stamped build next).
# Stock image, nothing halted, 3 runs a clock each side.
D=$1; O=$2; UF2=$3; OLD=$4
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8"
PT=~/rp2350/bin/picotool
mkdir -p "$O"
ex() { echo "\$ dory $*" | tee -a "$O/$T.txt"; "$D" "$@" $P 2>&1 | tee -a "$O/$T.txt"; echo "(rc ${PIPESTATUS[0]})" | tee -a "$O/$T.txt"; }
side() {
  ex info
  ex e200 reset --khz 6000
  sleep 1
  ex e200 status --khz 6000
  ex e200 nexus read 0x0 32 --khz 6000
  for k in 6000 1500; do for r in 1 2 3; do ex e200 profile --samples 4000 --gap-ms 0 --khz $k; done; done
  ex e200 top --samples 2000 --gap-ms 0 --khz 6000
  ex e200 audit --model "$HOME/dulse-hw-n24" --khz 6000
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
T=flash; flash "$UF2" > "$O/flash.txt" 2>&1 || { echo "new firmware didn't come up: back to $OLD" | tee -a "$O/flash.txt"; flash "$OLD" >> "$O/flash.txt" 2>&1; }
T=after; side
