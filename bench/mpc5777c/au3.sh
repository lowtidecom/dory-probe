#!/bin/bash
# AU3 (G8473): AU1's three images again with the audit as hand reading left it: an as-stored condition on another
# register (INTC_PSRn on its source's enables; 1963 rules) is a store-order rule, and a finding at the SVD's reset value is listed
# apart. Pre-registered: the INTC.PSR warnings go; LFAST, SRX and PASS move to the reset group; stock still shows
# PLLDIG.PLL1DV.MFD 10 (the image's own store: the reset value is 16, AU1 rd1); devb_dual and devb_blink still agree.
# Also stock's PLLDIG PLL1 words, to see whether PLL1 runs with that MFD.
# Usage: au3.sh DORY OUTDIR HW BLINK.bin
D=$1; O=$2; HW=$3; BLINK=$4; H=$(dirname "$0")
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
mkdir -p "$O"
ex() { local n=$1; shift; { echo "\$ dory $*"; "$D" "$@" $P 2>&1; echo "(rc $?)"; } | tee "$O/$n.txt"; }
aud() { local n=$1; shift; ex $n-st0 e200 status; ex $n e200 audit --model "$HW" "$@"; "$D" e200 audit --model "$HW" "$@" $P --json > "$O/$n.json" 2>&1; ex $n-st1 e200 status; }
ex s0-reset e200 reset; sleep 1
aud s1-stock
ex s2-pll1 e200 nexus read 0xFFE74020 0x14
ex s3-pll0 e200 nexus read 0xFFE74000 8
ex d0-rh e200 reset --halt
ex d1-load e200 run-ram "$H/devb_dual_long.bin" --at 0x40000000 --swt-off
sleep 0.5
aud d2-dual
ex b0-rh e200 reset --halt
ex b1-load e200 run-ram "$BLINK" --at 0x40000000
sleep 0.5
aud b2-blink
ex z0-reset e200 reset; sleep 1
ex z1-status e200 status
