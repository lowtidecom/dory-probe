#!/bin/bash
# PW47 (N list 47, G9413 item a): `pmc --latch`, PMC0's watchpoint (#23) through WT/DTSTC into DC1, on stock with
# Core0 running. Core0 halts only to set up and read the end (as `pmc --events`); Core1 never touched; no reset.
# Dory as built from this commit on the bench. 3 rounds, one attach a command.
# Pre-registered 2026-12-08, before the run (stock's rates from the docs' `pmc --events`: cycles ~50.0M a second,
# stores ~8350 a second at a 1 kHz tick; each round measures them again first, `pmc --events cycles,stores`):
#  - set-up: the rate count rc 0, cycles 45-55M a second, stores 7000-10000 a second.
#  - H cycles: `--latch 50000000 --every-ms 10`, rc 0, the hit within 10% of 50000000 / (that round's cycle rate),
#    plus up to 30 ms (a poll and a read); counted at the end >= 50000000; counter bit 31.
#  - H stores: `--latch 1000 --every-ms 5`, rc 0, the hit within 1000 / (that round's store rate) +- 25% + 20 ms;
#    counter bit 14 (2^14 >= 1000), PMC0 started at 0x3c18 (16384 - 1000).
#  - H small: `--latch 1 --events stores --every-ms 0`: rc 0, a hit under 20 ms (bit 1 from a start of 1).
#  - control (must fail): `--latch 2147483648 --events stores --seconds 1`: a latch (stores can't reach 2^31 in 1 s;
#    expect rc 3, no latch).
#  - after every command: `pmc` (the registers) shows PMGC0, PMLCa0-3 and PMC1-3 as before the round, and safety
#    unchanged from the round's start (no new NCF).
D=~/dory-5777w/host/target/release/dory
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
O=~/pw47-n47; mkdir -p $O
cd ~
n=0
ex() { n=$((n + 1)); local f=$(printf "%s/%02d.txt" "$O" $n); { echo "\$ dory $*"; timeout 180 $D "$@" $P 2>&1; echo "(rc $?)"; } > $f; }
for a in 1 2 3; do
  ex e200 safety
  ex e200 pmc
  ex e200 pmc --events cycles,stores --seconds 1
  ex e200 pmc --events cycles --latch 50000000 --every-ms 10 --seconds 3
  ex e200 pmc --events stores --latch 1000 --every-ms 5 --seconds 2
  ex e200 pmc --events stores --latch 1 --every-ms 0 --seconds 1
  ex e200 pmc --events stores --latch 2147483648 --seconds 1
  ex e200 pmc
  ex e200 safety
done
ex e200 status
for f in $O/*.txt; do echo "== $f"; cut -c1-260 $f | head -20; done
grep -h "(rc" $O/*.txt | sort | uniq -c
