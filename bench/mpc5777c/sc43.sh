#!/bin/bash
# SC43 (N list 43, G9215): e200 stcu on stock, then once with --unhalt (coordinator: list 42's G6 OK covers one more
# run on stock; read only, HLT2 bit 13 put back, read back in the run and in a fresh attach).
# Pre-registered 2026-12-08: plain stcu: SIU_RSR as safety reads it, JCOMP "already up" (the status before raised it),
# HLT2 0x8000e333 and "STCU2 not read ... --unhalt lifts it"; --unhalt: HLTACK2 cleared and back within a few reads,
# HLT2 0x8000e333 after; STCU2 words all 0 as in ST42 (no self-test after a pin reset; this board was last reset by
# pin), both verdicts "nothing recorded"; the fresh attach reads HLT2 0x8000e333 and HLTACK2 with the STCU bit set;
# every rc 0.
D=~/dory-5777w/host/target/release/dory
HW=~/dulse-hw-n33b
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
O=~/sc43-n43; mkdir -p $O
cd ~
n=0
ex() { n=$((n + 1)); local f=$(printf "%s/%02d.txt" "$O" $n); { echo "\$ dory $*"; timeout 180 $D "$@" $P 2>&1; echo "(rc $?)"; } > $f; }
ex e200 status
ex e200 stcu
ex e200 stcu --unhalt
ex e200 periph SIU.HLT2,SIU.HLTACK2 --model $HW
ex e200 stcu --json
ex e200 status
for f in $O/*.txt; do echo "== $f"; cut -c1-260 $f | head -20; done
grep -h "(rc" $O/*.txt | sort | uniq -c
# Run 2026-12-08 (nexus-runs/sc43-n43, dory ed817fc): 6 commands rc 0. Plain stcu: RSR 0x40008080 ERS, JCOMP "already
# up", "STCU2 not read: SIU_HLT2 0x8000e333". --unhalt: HLTACK2 cleared after 1 read, back after 1, HLT2 0x8000e333;
# every word 0 but WDG 0x0000ffff, both verdicts "nothing recorded". The prediction "all 0 as in ST42" missed WDG:
# ST42's `safety` line doesn't print WDG, so it wasn't compared, and the SVD gives its reset as 0 (so something
# after the reset wrote it, or the SVD is wrong; not settled here). Fresh attach (periph): HLT2 and HLTACK2 both 0x8000e333,
# STCU set in each. The JSON run: read false, jcomp already_up.
