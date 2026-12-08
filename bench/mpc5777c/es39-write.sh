#!/bin/bash
# ES39 write (N list 39 item 3, pre-registered 2026-12-08; m77-etpu's target, run only after they've checked the dry
# run): P271's AN4907 cut image, 20 s (crank stalled, INJ frozen), then on eTPU_C ch2 (INJ, CPBA 0x94) P_INJECTION
# (+0x05, 24-bit, PSE mirror) set to 0x0a55a5, read back, set back to 0x0004d0, read back, the 16 bytes at 0xffe084a0
# read around each. Predictions: +4 reads 0x020004d0 before, 0x020a55a5 after the first set (counter byte 0x02 kept),
# 0x020004d0 after the restore; +0, +8 and +c (0x020004c8, 0x010004e0, 0) the same in all three reads; every command
# rc 0; `etpu set` says "reads 0xa55a5" then "reads 0x4d0" with no "rest of the word moved" line. No 32-bit write
# (m77-etpu: no safe 32-bit field in the stalled image).
D=~/dory-5777w/host/target/release/dory
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
N="--param inj=4:injection_counter@4,p_injection@5"
O=~/es39-n39/write; mkdir -p $O
cd ~
n=0
ex() { n=$((n + 1)); local f=$(printf "%s/%02d.txt" "$O" $n); { echo "\$ dory $*"; timeout 180 $D "$@" $P 2>&1; echo "(rc $?)"; } > $f; }
ex e200 reset --halt --json
ex e200 run-ram etpu-probe/p271_an4907-cut.bin --at 0x40074000 --entry 0x4007e000 --swt-off --json
sleep 20
ex e200 nexus read 0xFFE084A0 16
ex e200 etpu set 2 p_injection=0x0a55a5 --engine c $N
ex e200 nexus read 0xFFE084A0 16
ex e200 etpu set 2 p_injection=0x0004d0 --engine c $N
ex e200 nexus read 0xFFE084A0 16
ex e200 etpu params 2 --engine c $N
ex e200 reset
for f in $O/0[3-9].txt; do grep -v '^\$' $f | tr '\n' ' ' | cut -c1-300; echo; done
grep -h "(rc" $O/*.txt | sort | uniq -c
# Run 2026-12-08 (nexus-runs/es39-n39/write, dory 85f830c, after m77-etpu checked the dry run): every prediction held,
# 9 commands rc 0. +4 went 0x020004d0 -> 0x020a55a5 -> 0x020004d0, the other three words unchanged, the counter 0x02
# throughout.
