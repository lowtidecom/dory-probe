#!/bin/bash
# PL10 (G8472): with firmware 1851063, where a probe-looped PC FIFO pass's time goes on the probe. PL9 fitted ~165 us
# fixed + its TCKs a pass. Pre-registered: most of the fixed part is the record (framing it and handing it to USB,
# one a pass), and the DAP command is close to its TCK time (439 TCK: ~75 us at 6 MHz, ~300 at 1.5). If the DAP
# command is the larger, the fixed cost is per sequence (~38 TMS runs a pass) and not the record.
# Stock image, nothing halted, 3 runs at 6000 and 3 at 1500 kHz.
D=$1; O=$2
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8"
mkdir -p "$O"
ex() { echo "\$ dory $*" | tee -a "$O/pl10.txt"; "$D" "$@" $P 2>&1 | tee -a "$O/pl10.txt"; echo "(rc ${PIPESTATUS[0]})" | tee -a "$O/pl10.txt"; }
ex e200 reset --khz 6000
sleep 1
for k in 6000 1500; do for r in 1 2 3; do ex e200 profile --samples 4000 --gap-ms 0 --khz $k; done; done
ex e200 status --khz 6000
ex e200 safety --khz 6000
