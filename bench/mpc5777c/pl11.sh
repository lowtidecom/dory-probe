#!/bin/bash
# PL11 (G8478): firmware 3e91490 runs a DAP_JTAG_Sequence command as one PIO stream with TMS on the PIO, where
# 1851063 stopped between runs of equal TMS (~38 a PC FIFO pass, ~2.8 us each, PL10). Pre-registered, from PL10's
# fit (DAP command ~106 us fixed + ~508 TCK a pass; record ~50 us):
#  - the DAP command per pass drops to 80-95 us at 6000 kHz (was 191) and 295-320 us at 1500 (was 445): the
#    TCK time (439 TCK: 73 us, 293 us) plus a set-up of ~10-25 us;
#  - the record stays ~50 us, so a whole pass is ~130-145 us at 6000 (was ~248) and ~345-370 at 1500;
#  - nothing else changes: the same hot PCs as PL10 on stock, and the reads below the same as before the reflash.
# If the DAP command stays near 191 at 6000, the stream isn't taken (the fallback ran).
# Stock image, nothing halted, 3 runs at each clock.
# Runs (DORY-NEXT G8478): pl11-n25a 3e91490, pl11-n25b 92bf3de, pl11-n25c 6f33fcd, pl11-n25d 25c4318 (its own
# prediction in pl11-n25d/PREDICTION.txt, written before it ran). The prediction above was PL11a's, and wrong.
D=$1; O=$2
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8"
mkdir -p "$O"
ex() { echo "\$ dory $*" | tee -a "$O/pl11.txt"; "$D" "$@" $P 2>&1 | tee -a "$O/pl11.txt"; echo "(rc ${PIPESTATUS[0]})" | tee -a "$O/pl11.txt"; }
ex e200 reset --khz 6000
sleep 1
ex e200 status --khz 6000
ex e200 nexus read 0x0 32 --khz 6000
ex e200 nexus read 0xC3F800B4 8 --khz 1500
for k in 6000 1500; do for r in 1 2 3; do ex e200 profile --samples 4000 --gap-ms 0 --khz $k; done; done
ex e200 profile --samples 2000 --gap-ms 0 --host-loop --khz 6000
ex e200 audit --model "$HOME/dulse-hw-n24" --khz 6000
ex e200 safety --khz 6000
ex e200 status --khz 6000
