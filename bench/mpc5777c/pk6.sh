#!/bin/bash
# errata-debug.md PK6 (G8061's cause, DORY-NEXT item 6): the error registers around the faulted debugger load.
# PK5 read 0xFFF0_8000 as the XBIC; that's the XBAR (RM table 2-1). The XBIC is at 0xFFF0_C000: MCR, EIR, ESR (VLD,
# DPSEn/DPMEn data-phase mismatch, SLV/MST/SYN), EAR. The PBRIDGEs (A 0xC3F0_0000, B 0xFFF0_4000) have only MPRA/B,
# PACRs and OPACRs: no error capture, so they're read for completeness only.
# Pre-registered (2026-12-07): the fault is dory-n35's poke of PIT_MCR reading 0xC3FF_0004 (reserved, a bus error
# from PBRIDGE A, MCAR 0xC3FF_0004). That's an address error, not an attribute or data-phase integrity error, so
# I expect XBIC_ESR VLD 0 before and after, and nothing in the PBRIDGEs that changes; then G8061's cause is in the
# core (cleared by its next instruction, PK5), not the bus. If ESR VLD comes up with SLV = PBRIDGE A's port, the
# XBIC saw it, and EAR should read 0xC3FF_0004. ESR clears only on reset, so each boot starts from one.
# (run a read only XBIC_MCR: the count is bytes. Run b bus-errored at XBIC+4: 16 bytes go out as 64-bit
# accesses, which the XBIC refuses. Run c reads a word at a time.)
# Usage: pk6.sh DORY_NEW DORY_FAULT OUTDIR
N=$1
F=$2
O=$3
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
mkdir -p "$O"
rd() {
  # one word a read: the XBIC takes 32-bit accesses only (RM 10.6), and a longer read goes out 64-bit
  : > "$O/b$b-$1-xbic.txt"
  for w in 0 4 8 C; do "$N" e200 nexus read 0xFFF0C00$w 4 $P >> "$O/b$b-$1-xbic.txt" 2>&1; done
  echo "b$b $1 xbic $(grep -c '^0x' "$O/b$b-$1-xbic.txt") words" >> "$O/pk6.txt"
  "$N" e200 nexus read 0xC3F00000 8 $P > "$O/b$b-$1-pbra.txt" 2>&1
  "$N" e200 nexus read 0xC3F00020 16 $P >> "$O/b$b-$1-pbra.txt" 2>&1
  : > "$O/b$b-$1-pbrb.txt"
  for a in 00 04 20 24 28 2C; do "$N" e200 nexus read 0xFFF040$a 4 $P >> "$O/b$b-$1-pbrb.txt" 2>&1; done
}
pp() { "$N" e200 poke 0xC3FF00F0 0x$2 $P > "$O/b$b-$1-poke.txt" 2>&1; echo "b$b $1 pit poke rc=$?" >> "$O/pk6.txt"; }
for b in 1 2 3; do
  "$N" e200 reset $P > "$O/b$b-reset.txt" 2>&1
  sleep 1
  "$N" e200 halt $P > /dev/null 2>> "$O/b$b.err"
  rd clean
  pp clean 11111111
  "$F" e200 poke 0xC3FF0000 0x1 $P > "$O/b$b-fault.txt" 2>&1
  echo "b$b fault rc=$?" >> "$O/pk6.txt"
  "$N" e200 spr mcsr $P > "$O/b$b-mcsr.txt" 2>&1
  "$N" e200 spr mcar $P >> "$O/b$b-mcsr.txt" 2>&1
  rd fault
  pp after 22222222
  "$N" e200 step $P > "$O/b$b-step1.txt" 2>&1
  rd step1
  pp step1 33333333
  "$N" e200 nexus write 0xC3FF00F0 0x0 --no-readback $P >> "$O/b$b.err" 2>&1
done
"$N" e200 reset $P > "$O/end-reset.txt" 2>&1
sleep 2
"$N" e200 status $P > "$O/end-status.txt" 2>&1
cat "$O/pk6.txt" "$O/end-status.txt"
for f in "$O"/b*-xbic.txt; do echo "== $f"; cat "$f"; done
