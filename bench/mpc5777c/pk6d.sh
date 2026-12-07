#!/bin/bash
# errata-debug.md PK6 d: XBIC_ESR/EAR bus-error over Nexus (run c), so read them as the core does (`peek --view
# bypass`, a stuffed supervisor load) before and after dory-n35's fault, and after one step. Pre-registered: if the
# core reads them, ESR VLD 0 throughout (as PK6 predicted); if the core's load faults too, that's a second way into
# G8061 and the step should clear it as in PK5.
# Usage: pk6d.sh DORY_NEW DORY_FAULT OUTDIR
N=$1
F=$2
O=$3
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
mkdir -p "$O"
cr() { : > "$O/b$b-$1.txt"; for w in 0 4 8 C; do "$N" e200 peek 0xFFF0C00$w --view bypass $P >> "$O/b$b-$1.txt" 2>&1; echo "(rc $?)" >> "$O/b$b-$1.txt"; done; }
for b in 1 2 3; do
  "$N" e200 reset $P > "$O/b$b-reset.txt" 2>&1
  sleep 1
  "$N" e200 halt $P > /dev/null 2>> "$O/b$b.err"
  cr clean
  "$N" e200 step $P > "$O/b$b-step0.txt" 2>&1
  "$F" e200 poke 0xC3FF0000 0x1 $P > "$O/b$b-fault.txt" 2>&1
  cr fault
  "$N" e200 step $P > "$O/b$b-step1.txt" 2>&1
  cr step1
  "$N" e200 nexus write 0xC3FF0000 0x0 --no-readback $P >> "$O/b$b.err" 2>&1
done
"$N" e200 reset $P > "$O/end-reset.txt" 2>&1
sleep 2
"$N" e200 status $P > "$O/end-status.txt" 2>&1
for f in "$O"/b*-clean.txt "$O"/b*-fault.txt "$O"/b*-step1.txt; do echo "== $f"; cat "$f"; done
cat "$O/end-status.txt"
