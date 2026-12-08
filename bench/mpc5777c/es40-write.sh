#!/bin/bash
# ES40 write (N list 40 G9203, pre-registered 2026-12-08; m77-etpu's target, run only after they've checked the dry run):
# P271's AN4907 cut image, 20 s (crank stalled, INJ frozen), then one `etpu set --restore` on eTPU_C ch2 (INJ, CPBA
# 0x94): INJECTION_COUNTER (+0x04, 8-bit, sub-word) = 0x5a and P_INJECTION (+0x05, 24-bit, PSE) = 0x0a55a5, both in,
# the word read, then restored last first. The 16 bytes at 0xffe084a0 read before and after. Predictions: before
# 0x020004c8 0x020004d0 0x010004e0 0; `etpu set` says "reads 0x5a", "reads 0xa55a5", "with every write in, 0xffe084a4
# read 0x5a0a55a5", "restored 0x4d0, reads 0x4d0", "restored 0x2, reads 0x2", with no "rest of the word" line; after,
# the same four words as before; every command rc 0.
D=~/dory-5777w/host/target/release/dory
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
N="--param inj=4:injection_counter@4,p_injection@5"
O=~/es40-n40/write; mkdir -p $O
cd ~
n=0
ex() { n=$((n + 1)); local f=$(printf "%s/%02d.txt" "$O" $n); { echo "\$ dory $*"; timeout 180 $D "$@" $P 2>&1; echo "(rc $?)"; } > $f; }
ex e200 reset --halt --json
ex e200 run-ram etpu-probe/p271_an4907-cut.bin --at 0x40074000 --entry 0x4007e000 --swt-off --json
sleep 20
ex e200 nexus read 0xFFE084A0 16
ex e200 etpu set 2 injection_counter=0x5a,p_injection=0x0a55a5 --engine c $N --restore
ex e200 nexus read 0xFFE084A0 16
ex e200 etpu params 2 --engine c $N
ex e200 reset
for f in $O/0[3-7].txt; do cat $f | cut -c1-240; done
grep -h "(rc" $O/*.txt | sort | uniq -c
# Run 2026-12-08 (nexus-runs/es40-n40/write, dory ebc9796, after m77-etpu's OK): every prediction held, 7 commands rc 0.
# "with every write in, 0xffe084a4 read 0x5a0a55a5", restored 0x4d0 then 0x2, the four words the same before and after.
