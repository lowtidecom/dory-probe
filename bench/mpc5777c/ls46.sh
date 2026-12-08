#!/bin/bash
# LS46 (N list 46, G9407 + G9408): read-only on stock, no reset, nothing halted, 3 attaches (each command a fresh
# attach), dory 5a020ac on the bench.
# Pre-registered 2026-12-08, before the run:
#  - G9407 `safety`, each attach: "lockstep: on (SIU_LOCKSTEP LSE 1); checker mismatch NCF 10 RCCU_0 clear, 11 RCCU_1
#    clear"; "SIU_RSR 0x40008080: last reset ERS (external pin); XOSC 1 WKPCFG 1 XOSCHIGH 0 ABR 0 BOOTCFG 0"; the SSCM
#    line "STATUS:MEMCONFIG 0x0e700020 (NXEN (Core0 Nexus on))"; FCCU NORMAL with NCF 42/43 set as always; the three
#    the same, and the same as SV45's (no new words read).
#  - G9408 `etpu id`: DID 0x4822401d NDEDI (eTPU_A/B) over IR 0b10010, as 2026-12-06; `etpu status --engine a|c`:
#    DC/DS read with no engine halt; not halted, microPC/CFSR 0 (only read in debug mode); OSR 0x201 after.
#  - every command rc 0.
D=~/dory-5777w/host/target/release/dory
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
O=~/ls46-n46; mkdir -p $O
cd ~
n=0
ex() { n=$((n + 1)); local f=$(printf "%s/%02d.txt" "$O" $n); { echo "\$ dory $*"; timeout 180 $D "$@" $P 2>&1; echo "(rc $?)"; } > $f; }
for a in 1 2 3; do
  ex e200 safety
  ex e200 etpu id
  ex e200 etpu status --engine a
  ex e200 etpu status --engine c
done
ex e200 status
for f in $O/*.txt; do echo "== $f"; cut -c1-220 $f | head -40; done
grep -h "(rc" $O/*.txt | sort | uniq -c
