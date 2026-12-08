#!/bin/bash
# SV45 (N list 45, G9403): SV44's chunk 2 (from DSPI_A, 25 blocks) again on M's model from dulse dev 2a231523
# (~/dulse-hw-n45: EIM.EICHD2_WORD2 absent; CSE/EBI still `requires SIU.HLT1.X==0` gates, M's Halted transitions are
# in its next batch). Read-only, the core running, stock.
# Pre-registered 2026-12-08: EBI "halted by SIU.HLT1.EBI (1): not read" from the model; EQADC_A/B skip TST and read on
# without an error as SV44; EIM skips EICHD2_WORD2 ("absent in the model") and reads its other registers; 0
# unexplained bus-error stops in the chunk (SV44 had one, EIM); no "field's name" line; PC checks running; safety the
# same before and after; every command rc 0.
D=~/dory-5777w/host/target/release/dory
HW=~/dulse-hw-n45
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
O=~/sv45-n45; mkdir -p $O
cd ~
n=0
ex() { n=$((n + 1)); local f=$(printf "%s/%02d.txt" "$O" $n); { echo "\$ dory $*"; timeout 900 $D "$@" $P 2>&1; echo "(rc $?)"; } > $f; }
ex e200 status
ex e200 safety
ex e200 periph --survey --model $HW --max-blocks 25 --from DSPI_A
ex e200 safety
ex e200 status
for f in $O/*.txt; do echo "== $f"; cut -c1-220 $f | head -60; done
grep -h "(rc" $O/*.txt | sort | uniq -c
