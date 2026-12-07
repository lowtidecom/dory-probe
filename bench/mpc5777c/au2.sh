#!/bin/bash
# AU2 (G8473): the control again, as AU1's couldn't plant: on stock the CRC is held by SIU_HLT2 (the image's), so the
# Nexus write to CFG1 bus-errored and the CRC audit read nothing. Here the control runs over devb_dual, which leaves
# the SIU_HLTn at reset. Pre-registered:
#  - c0: the CRC audit reads CRC's words with no bus error and reports nothing for CRC.CFG1.POLYG;
#  - c1/c2: CFG1 written 0x0000000C (POLYG = 3) and read back 0x0000000C;
#  - c3/c4: the CRC audit reports CRC.CFG1.POLYG as an error (ERR007116, value 3), the same twice;
#  - c5/c6: put back to 0, the finding goes;
#  - every audit leaves the core running (status before and after).
# Also: the whole audit on stock again, to name the blocks behind AU1's 202 bus errors; and `safety --panel` (G8474)
# over devb_blink, whose run-ram doesn't pass --swt-off.
# Usage: au2.sh DORY OUTDIR HW BLINK.bin
D=$1; O=$2; HW=$3; BLINK=$4; H=$(dirname "$0")
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
mkdir -p "$O"
ex() { local n=$1; shift; { echo "\$ dory $*"; "$D" "$@" $P 2>&1; echo "(rc $?)"; } | tee "$O/$n.txt"; }
aud() { local n=$1; shift; ex $n-st0 e200 status; ex $n e200 audit --model "$HW" "$@"; "$D" e200 audit --model "$HW" "$@" $P --json > "$O/$n.json" 2>&1; ex $n-st1 e200 status; }
ex s0-reset e200 reset; sleep 1
aud s3-stock
ex d0-rh e200 reset --halt
ex d1-load e200 run-ram "$H/devb_dual_long.bin" --at 0x40000000 --swt-off
sleep 0.5
aud c0-crc-before --block CRC
ex c1-plant e200 nexus write 0xFFE68000 0x0000000C
ex c2-read e200 nexus read 0xFFE68000 4
aud c3-crc-planted --block CRC
aud c4-crc-planted --block CRC
ex c5-putback e200 nexus write 0xFFE68000 0x00000000
ex c5-read e200 nexus read 0xFFE68000 4
aud c6-crc-after --block CRC
if [ -f "$BLINK" ]; then
  ex b0-rh e200 reset --halt
  ex b1-load e200 run-ram "$BLINK" --at 0x40000000
  sleep 0.5
  ex b2-panel e200 safety --panel --interval-ms 1000 --seconds 5
  "$D" e200 safety --panel --interval-ms 500 --seconds 3 --json $P > "$O/b3-panel.json" 2>&1
  ex b4-status e200 status
fi
ex z0-reset e200 reset; sleep 1
ex z1-status e200 status
ex z2-panel e200 safety --panel --interval-ms 1000 --seconds 3
