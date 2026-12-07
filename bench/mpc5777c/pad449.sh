#!/bin/bash
# PAD449 (N, list 28 item 1, for m77-etpu): pad 449 (ETPUC8) with stock running, the owner having removed the P5C
# C9-C15 jumper. Boundary scan can't give a pad's level on this part (G8469: SAMPLE's data cell is the output path),
# so this reads it the way the part file's ETPUC8 ops do: GPDI449 (bit 16 of 0xC3F90FC0) under its PCR's pulls.
# PCR449 is the low half of the word at 0xC3F903C0 (PCR448 the high half, written back as read); only PA, OBE, IBE,
# the pull bits (mask 0x0F23) change, OBE stays 0 (nothing driven), IBE 1 (the input on). Three GPDI reads 20 ms apart
# as found, pulled up, pulled down; then the word put back exactly and read back.
# Pre-registered: unwired, so floating: 1,1,1 pulled up and 0,0,0 pulled down. High: 1 under both; low: 0 under both.
# Usage: pad449.sh DORY OUTDIR
D=$1; O=$2
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
mkdir -p "$O"
log() { echo "$*" | tee -a "$O/pad449.txt"; }
rd() { "$D" e200 nexus read "$1" 4 $P --json | jq -r '.result.words[0]'; }
gpdi3() { local s=""; for i in 1 2 3; do w=$(rd 0xC3F90FC0); s="$s $(( (w >> 16) & 1 ))"; sleep 0.02; done; echo "$s"; }
"$D" e200 status $P | tee -a "$O/pad449.txt"
"$D" e200 pins 449 $P | tee -a "$O/pad449.txt"
orig=$(rd 0xC3F903C0); log "PCR448/449 word as found: $orig"
log "as found GPDI449:$(gpdi3)"
for pull in up down; do
  [ $pull = up ] && v=$(( (orig & ~0x0F23) | 0x0103 )) || v=$(( (orig & ~0x0F23) | 0x0102 ))
  "$D" e200 nexus write 0xC3F903C0 $(printf 0x%08x $v) $P >> "$O/pad449.txt" 2>&1
  sleep 0.05
  log "pulled $pull ($(printf 0x%08x $v)): GPDI449:$(gpdi3)"
done
"$D" e200 nexus write 0xC3F903C0 $orig $P >> "$O/pad449.txt" 2>&1
log "put back: $(rd 0xC3F903C0) (was $orig)"
"$D" e200 pins 449 $P | tee -a "$O/pad449.txt"
"$D" e200 status $P | tee -a "$O/pad449.txt"
