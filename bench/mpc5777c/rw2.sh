#!/bin/bash
# errata-debug.md RW2: did RW1's Nexus-written SSR reset the part? SIU_RSR before and after, RWA read first.
# Usage: rw2.sh DORY OUTDIR
D=$1
O=$2
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
mkdir -p "$O"
q() { "$D" "$@" $P; }
rsr() { q e200 nexus read 0xC3F9000C 4 --json | jq -r '.result.words[0]'; }
for b in 1 2 3; do
  q e200 reset > "$O/b$b-reset0.txt" 2>&1
  sleep 1
  echo "b$b RSR after RESET_B $(rsr 2>> "$O/b$b.err")" | tee -a "$O/rw2.txt"
  q e200 nexus write 0xC3F90010 0x80000000 --no-readback > "$O/b$b-ssr.txt" 2>&1
  sleep 1
  echo "b$b RWA after SSR $(q e200 nexus reg 0x9 --json 2>> "$O/b$b.err" | jq -r '.result.value')" | tee -a "$O/rw2.txt"
  echo "b$b RSR after SSR $(rsr 2>> "$O/b$b.err")" | tee -a "$O/rw2.txt"
  # the same through the core, as H's P155 did it: halt, poke (a core store), go
  q e200 nexus reg 0x9 0x40012340 > /dev/null 2>> "$O/b$b.err"
  q e200 halt > /dev/null 2>> "$O/b$b.err"
  q e200 poke 0xC3F90010 0x80000000 > "$O/b$b-poke.txt" 2>&1
  q e200 go > /dev/null 2>> "$O/b$b.err"
  sleep 1
  echo "b$b RWA after core SSR $(q e200 nexus reg 0x9 --json 2>> "$O/b$b.err" | jq -r '.result.value')" | tee -a "$O/rw2.txt"
  echo "b$b RSR after core SSR $(rsr 2>> "$O/b$b.err")" | tee -a "$O/rw2.txt"
  q e200 status >> "$O/rw2.txt" 2>&1
done
q e200 reset > "$O/end-reset.txt" 2>&1
sleep 1
q e200 status | tee "$O/end-status.txt"
