#!/bin/bash
# SV44 (N list 44, G9219): the two SV43 survey chunks that held CSE and EBI, again, read-only, the core running.
# Pre-registered 2026-12-08 (dory fbcbe0a; the bench model ~/dulse-hw-n33b has the CSE/EBI requires gates and EQADC
# TST / XBAR PRS5 absent, not EIM.EICHD2_WORD2): CSE "halted by SIU.HLT1.CSE (1): not read" and EBI the same with
# SIU.HLT1.EBI, from the model, so WITHOUT the field-name label; EQADC_A/B skip TST ("1 absent in the model") and read
# on past it, whatever that gives (open: a later register may still bus-error); EIM still stops at EICHD2_WORD2;
# no "field's name" line anywhere; PC checks running; safety the same before and after; every command rc 0.
D=~/dory-5777w/host/target/release/dory
HW=~/dulse-hw-n33b
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
O=~/sv44-n44; mkdir -p $O
cd ~
n=0
ex() { n=$((n + 1)); local f=$(printf "%s/%02d.txt" "$O" $n); { echo "\$ dory $*"; timeout 900 $D "$@" $P 2>&1; echo "(rc $?)"; } > $f; }
ex e200 status
ex e200 safety
ex e200 periph --survey --model $HW --max-blocks 25
ex e200 periph --survey --model $HW --max-blocks 25 --from DSPI_A
ex e200 safety
ex e200 status
for f in $O/*.txt; do echo "== $f"; cut -c1-220 $f | head -60; done
grep -h "(rc" $O/*.txt | sort | uniq -c
# Run 2026-12-08 (nexus-runs/sv44-n44, dory fbcbe0a, one lock): 6 commands rc 0, as registered. CSE "halted by
# SIU.HLT1.CSE (1): not read" and EBI "halted by SIU.HLT1.EBI (1)", from the model's requires rules, no field-name
# label anywhere. EQADC_A/B skipped TST (1 absent in the model) and read the other 79 registers each without an error
# (EQADC_A 14 not at reset). EIM still stopped at EICHD2_WORD2 (the bench model hasn't M's absent for it). So these two
# chunks went from 5 bus-error stops (SV43) to 1. PC checks all running (1-2 targets), safety the same before and
# after (RSR ERS, FCCU NORMAL, NCF 42/43). "PASS: left out" printed by both.
