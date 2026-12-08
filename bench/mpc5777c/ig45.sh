#!/bin/bash
# IG45 (N list 45, G9401): the IGF one-bit comparison M asked for, under the coordinator's G6 terms: from
# `reset --halt` (stock never runs, SIU_HLT1 at its reset value), only SIU_HLT1.ETPUC set, IGF_0/1 MCR0 read over Nexus
# while the halt is acked, the request cleared and HLT1/HLTACK1 read back as found (in the run and a fresh attach),
# then a pin reset. No core bits, no other block bits, no REACM2. Three boots.
# Pre-registered 2026-12-08, M's prediction (the IGF gate needs both bits, §39.1.4): after reset --halt HLT1 reads
# 0x40000000 (CORE1 only) and HLTACK1 its ack; both IGF MCR0 read without a bus error; with ETPUC held (acked within a
# few reads) IGF_0.MCR0 STILL reads (its gate also needs EMIOS0) and IGF_1.MCR0 reads (ETPUA/EMIOS1 untouched); after
# the release HLT1 and HLTACK1 are back as found; the pin reset leaves stock running; every command rc 0. The other
# outcome, recorded if it comes: IGF_0.MCR0 bus-errors with ETPUC alone, so ETPUC is enough to stop IGF_0.
D=~/dory-5777w/host/target/release/dory
HW=~/dulse-hw-n33b
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
O=~/ig45-n45; mkdir -p $O
cd ~
n=0
ex() { n=$((n + 1)); local f=$(printf "%s/%02d.txt" "$O" $n); { echo "\$ dory $*"; timeout 180 $D "$@" $P 2>&1; echo "(rc $?)"; } > $f; }
for boot in 1 2 3; do
  ex e200 reset --halt
  ex e200 periph SIU.HLT1,SIU.HLTACK1,IGF_0.MCR0,IGF_1.MCR0 --model $HW
  ex e200 periph IGF_0.MCR0,IGF_1.MCR0 --hold SIU.HLT1.ETPUC --model $HW
  ex e200 periph SIU.HLT1,SIU.HLTACK1 --model $HW
  ex e200 reset
  ex e200 status
done
for f in $O/*.txt; do echo "== $f"; cut -c1-220 $f | head -30; done
grep -h "(rc" $O/*.txt | sort | uniq -c
