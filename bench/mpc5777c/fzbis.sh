#!/bin/bash
# freeze.md FZ4 bisect step: one dory build, dual-loop running, SWT_A FRZ 1 for 1 s, no halt. Prints the ticks.
# Usage: fzbis.sh DORY OUT
D=$1; O=$2; H=$(dirname "$0")
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
SW=0xFFF38000
"$D" e200 reset --halt $P > /dev/null 2>> "$O.err"
"$D" e200 run-ram "$H/dual-loop.bin" --at 0x40010000 --swt-off $P > /dev/null 2>> "$O.err"
sleep 0.5
"$D" e200 nexus write $SW 0xFF00004A $P > /dev/null 2>> "$O.err"
"$D" e200 nexus write 0xFFF38008 0xFFFFFFFF $P > /dev/null 2>> "$O.err"
"$D" e200 nexus write $SW 0xFF00004B $P > /dev/null 2>> "$O.err"
sleep 1
"$D" e200 nexus write $SW 0xFF00004A $P > /dev/null 2>> "$O.err"
co=$("$D" e200 nexus read 0xFFF38014 4 --json $P 2>> "$O.err" | jq -r '.result.words[0]')
echo "ticks $((0xFFFFFFFF - co))" | tee "$O"
"$D" e200 reset $P > /dev/null 2>> "$O.err"
