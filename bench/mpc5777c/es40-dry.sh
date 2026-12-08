#!/bin/bash
# ES40 dry run (N list 40 G9203, m77-etpu's target; asked, run only on their yes): P271's AN4907 cut image, 20 s, then
# `etpu set --dry-run` of eTPU_C ch2 INJ INJECTION_COUNTER (+0x04, 8-bit) = 0x5a and P_INJECTION (+0x05, 24-bit) =
# 0x0a55a5 in one command. Reads only on SDM. Prediction: an 8-bit write at 0xffe084a4, RWD 0x5a, bytes 0xff000000,
# was 0x2; a PSE write at 0xffe0c4a4, RWD 0x000a55a5, bytes 0x00ffffff, was 0x4d0; the 16 bytes at 0xffe084a0 read
# 0x020004c8 0x020004d0 0x010004e0 0 as in ES38/ES39.
D=~/dory-5777w/host/target/release/dory
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
N="--param inj=4:injection_counter@4,p_injection@5"
O=~/es40-n40/dry; mkdir -p $O
cd ~
n=0
ex() { n=$((n + 1)); local f=$(printf "%s/%02d.txt" "$O" $n); { echo "\$ dory $*"; timeout 180 $D "$@" $P 2>&1; echo "(rc $?)"; } > $f; }
ex e200 reset --halt --json
ex e200 run-ram etpu-probe/p271_an4907-cut.bin --at 0x40074000 --entry 0x4007e000 --swt-off --json
sleep 20
ex e200 nexus read 0xFFE084A0 16
ex e200 etpu set 2 injection_counter=0x5a,p_injection=0x0a55a5 --engine c $N --dry-run
ex e200 reset
for f in $O/0[3-5].txt; do cat $f | cut -c1-240; done
grep -h "(rc" $O/*.txt | sort | uniq -c
# Run 2026-12-08 (nexus-runs/es40-n40/dry, dory ebc9796): as predicted, 5 commands rc 0; checked by m77-etpu.
