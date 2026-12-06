#!/bin/bash
# errata-debug.md RW1 (ERR001279): the core Nexus RWA/RWD/RWCS across a reset with JCOMP held.
# Usage: rw1.sh DORY OUTDIR
D=$1
O=$2
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
mkdir -p "$O"
q() { "$D" "$@" $P; }
rd() { for i in 0x9 0xA 0x7; do q e200 nexus-reg $i --json | jq -r '.result.value'; done | tr '\n' ' '; echo; }
set3() { q e200 nexus-reg 0x7 0x0 > /dev/null; q e200 nexus-reg 0x9 0x40012340 > /dev/null; q e200 nexus-reg 0xA 0x5A5A1234 > /dev/null; }
for b in 1 2 3; do
  q e200 reset > "$O/b$b-reset0.txt" 2>&1
  sleep 1
  set3 2>> "$O/b$b.err"
  echo "b$b set       $(rd 2>> "$O/b$b.err")" | tee -a "$O/rw1.txt"
  q e200 status > /dev/null 2>> "$O/b$b.err"
  echo "b$b control   $(rd 2>> "$O/b$b.err")" | tee -a "$O/rw1.txt"
  q e200 reset > "$O/b$b-resetA.txt" 2>&1
  sleep 1
  echo "b$b RESET_B   $(rd 2>> "$O/b$b.err")" | tee -a "$O/rw1.txt"
  set3 2>> "$O/b$b.err"
  echo "b$b set again $(rd 2>> "$O/b$b.err")" | tee -a "$O/rw1.txt"
  # software system reset: SIU_SRCR SSR (0xC3F9_0010 bit 0), written over Nexus with the core running
  q e200 nexus write 0xC3F90010 0x80000000 --no-readback > "$O/b$b-ssr.txt" 2>&1
  sleep 1
  echo "b$b SSR       $(rd 2>> "$O/b$b.err")" | tee -a "$O/rw1.txt"
  q e200 status >> "$O/rw1.txt" 2>&1
done
q e200 reset > "$O/end-reset.txt" 2>&1
sleep 1
q e200 status | tee "$O/end-status.txt"
