#!/bin/bash
# PH42 (N list 42, G9210): `e200 periph` on stock, read-only, over Core0's Nexus with the core running.
# Pre-registered 2026-12-08: SIU.HLT2 reads 0x8000e333 (stock, as `safety` reads it) with STCU among its fields;
# `periph stcu2` names STCU2 halted by SIU.HLT2.STCU and reads nothing (no bus error lines); SIU.RSR reads as
# `e200 safety` reads it in the same job; STM's registers read without a bus error (CNT may read the same twice:
# JCOMP up holds the debug freeze and the STM stops in it, so that isn't a failure); every periph run ends "the core
# running"; every command rc 0.
D=~/dory-5777w/host/target/release/dory
HW=~/dulse-hw-n33b
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
O=~/ph42-n42; mkdir -p $O
cd ~
n=0
ex() { n=$((n + 1)); local f=$(printf "%s/%02d.txt" "$O" $n); { echo "\$ dory $*"; timeout 180 $D "$@" $P 2>&1; echo "(rc $?)"; } > $f; }
ex e200 status
ex e200 periph SIU.HLT2,SIU.RSR --model $HW
ex e200 periph stcu2 --model $HW
ex e200 periph STM --model $HW
ex e200 periph STM --model $HW --json
ex e200 safety
ex e200 status
for f in $O/*.txt; do echo "== $f"; cat $f | cut -c1-200 | head -40; done
grep -h "(rc" $O/*.txt | sort | uniq -c
# Run 2026-12-08 (nexus-runs/ph42-n42, dory 4278ce1): held, 7 commands rc 0. SIU.HLT2 0x8000e333 with STCU; STCU2
# "not read, halted by SIU.HLT2.STCU (1)"; SIU.RSR 0x40008080 (ERS) as safety read it; STM read clean, every word 0
# (stock leaves the STM off, CR 0), so CNT the same twice; the core running throughout.
