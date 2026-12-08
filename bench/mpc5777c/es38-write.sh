#!/bin/bash
# ES38 write (N list 38, pre-registered 2026-12-08, G9173; m77-etpu's target, run only on their OK): P271's AN4907 cut
# image, 20 s (crank stalled, INJ frozen), then on eTPU_C ch2 (INJ, CPBA 0x94) INJECTION_COUNTER (+0x04, 8-bit) set to
# 0x5a, read back, set to 2, read back, the word at 0xffe084a4 read around each. Predictions: the word 0x020004d0 before,
# 0x5a0004d0 after the first set, 0x020004d0 after the restore; P_INJECTION (low 24 bits) 0x0004d0 throughout; every
# command rc 0, `etpu set` says "reads 0x5a" then "reads 0x2" with no "rest of the word moved" line. The words at
# 0xffe084a0, +8 and +c (0x020004c8, 0x010004e0, 0) the same in all three reads (m77-etpu asked: checked go 2026-12-08).
# ~/es38/etpu_inj_min.h on the bench is bench/mpc5777c/es38-etpu_inj_min.h here
D=~/dory-5777w/host/target/release/dory
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
H=~/es38/etpu_inj_min.h
O=~/es38-n38/write; mkdir -p $O
cd ~
n=0
ex() { n=$((n + 1)); local f=$(printf "%s/%02d.txt" "$O" $n); { echo "\$ dory $*"; timeout 180 $D "$@" $P 2>&1; echo "(rc $?)"; } > $f; }
ex e200 reset --halt --json
ex e200 run-ram etpu-probe/p271_an4907-cut.bin --at 0x40074000 --entry 0x4007e000 --swt-off --json
sleep 20
ex e200 nexus read 0xFFE084A0 16
ex e200 etpu set 2 injection_counter=0x5a --engine c --names $H
ex e200 nexus read 0xFFE084A0 16
ex e200 etpu set 2 injection_counter=2 --engine c --names $H
ex e200 nexus read 0xFFE084A0 16
ex e200 etpu params 2 --engine c --names $H
ex e200 reset
for f in $O/0[3-9].txt; do grep -v '^\$' $f | tr '\n' ' ' | cut -c1-300; echo; done
grep -h "(rc" $O/*.txt | sort | uniq -c
# Run 2026-12-08 (nexus-runs/es38-n38/write, dory 011b593): every prediction held, 9 commands rc 0. +4 went
# 0x020004d0 -> 0x5a0004d0 -> 0x020004d0, the other three words unchanged, P_INJECTION 0x0004d0 throughout.
