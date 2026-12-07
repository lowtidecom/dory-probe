#!/bin/bash
# SP30 (N, list 30 item 1): where the read-only safety status blocks are on the 3N45H, before the panel reads them.
# The sources disagree on bases: STCU2 SVD 0xC3FF4000 / RM system map 0xC3FF8000; XBIC SVD 0xFFF08000 / RM
# 0xFFF0C000; PCU M's ledger 0xFFF50000 (RM Table 4-1) / RM map 0xFFF54000; SSCM (not in the SVD) RM 0xFFFFC000.
# Nexus reads only (stock running, nothing halted, nothing written), each candidate window read twice; an
# unmapped one bus-errors. FCCU NCFs read before and after, in case a bus error flags one.
# Pre-registered: the RM map's bases answer (STCU2 0xC3FF8000, XBIC 0xFFF0C000, PCU 0xFFF54000, SSCM 0xFFFFC000) and the
# others bus-error; STCU2 status at reset values after a normal boot (LBS/LBE etc. as the BAM's off-line test left them,
# unknown); XBIC_ESR 0, PCU_CESR error bits 0, SIU_RSR the external-pin reset (0x4000_8080-ish), LOCKSTEP LSE 1.
# Usage: sp30.sh DORY OUTDIR
D=$1; O=$2
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
mkdir -p "$O"
ex() { { echo "\$ dory $*"; "$D" "$@" $P 2>&1; echo "(rc $?)"; } | tee -a "$O/sp30.txt"; }
ex e200 safety
for r in 1 2; do
  for a in 0xC3FF4000 0xC3FF8000; do ex e200 nexus read $a 64; done
  for a in 0xFFF08000 0xFFF0C000; do ex e200 nexus read $a 16; done
  for a in 0xFFF50000 0xFFF54000; do ex e200 nexus read $a 64; done
  ex e200 nexus read 0xFFFFC000 32
  ex e200 nexus read 0xC3F9000C 4
  ex e200 nexus read 0xC3F9001C 4
  ex e200 nexus read 0xC3F909D4 4
done
ex e200 safety
ex e200 status
# Outcome (SP30b, same day): the pre-registration was wrong. The RM map as extracted has each name one row down;
# the SVD bases answer (STCU2 0xC3FF4000, halted on stock so it bus-errors; PCU 0xFFF50000; SSCM 0xFFFF8000).
