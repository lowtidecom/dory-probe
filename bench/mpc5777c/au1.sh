#!/bin/bash
# AU1 (G8473): `e200 audit` on the DEVB. dulse's MPC5777C model (dev 9ff3bdbd: the protocols files, and the SVD at the hw/svd pin f374af80, not the stale checkout) in
# HW. Pre-registered:
#  - every audit leaves the core running (status before and after: OSR with no DEBUG) and writes nothing;
#  - control: CRC.CFG1 (0xFFE68000) planted with POLYG = 3 on stock: the CRC audit reports ERR007116's rule
#    (CRC.CFG1.POLYG, error) and nothing else changes; with CFG1 put back to 0 the finding goes;
#  - stock, devb_dual and devb_blink: whatever it finds is written down as found (no prediction on the images'
#    own configuration), each finding then read by hand against the rule before it is called real.
# 2 runs of each audit (the same answer twice, or it says why not). Stock at the end.
# Usage: au1.sh DORY OUTDIR HW BLINK.bin
D=$1; O=$2; HW=$3; BLINK=$4; H=$(dirname "$0")
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
mkdir -p "$O"
ex() { local n=$1; shift; { echo "\$ dory $*"; "$D" "$@" $P 2>&1; echo "(rc $?)"; } | tee "$O/$n.txt"; }
aud() { local n=$1; shift; ex $n-st0 e200 status; ex $n e200 audit --model "$HW" "$@"; "$D" e200 audit --model "$HW" "$@" $P --json > "$O/$n.json" 2>&1; ex $n-st1 e200 status; }
ex s0-reset e200 reset; sleep 1
aud s1-stock
aud s2-stock
# the control
aud c0-crc-before --block CRC
ex c1-plant e200 nexus write 0xFFE68000 0x0000000C
ex c2-read e200 nexus read 0xFFE68000 4
aud c3-crc-planted --block CRC
aud c4-crc-planted --block CRC
ex c5-putback e200 nexus write 0xFFE68000 0x00000000
aud c6-crc-after --block CRC
ex c7-reset e200 reset; sleep 1
# devb_dual
ex d0-rh e200 reset --halt
ex d1-load e200 run-ram "$H/devb_dual_long.bin" --at 0x40000000 --swt-off
sleep 0.5
aud d2-dual
aud d3-dual
# devb_blink
if [ -f "$BLINK" ]; then
  ex b0-rh e200 reset --halt
  ex b1-load e200 run-ram "$BLINK" --at 0x40000000
  sleep 0.5
  aud b2-blink
  aud b3-blink
fi
ex z0-reset e200 reset; sleep 1
ex z1-status e200 status
ex z2-safety e200 safety
