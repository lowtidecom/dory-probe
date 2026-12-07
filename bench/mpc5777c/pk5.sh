#!/bin/bash
# errata-debug.md PK5 (G8061): does one step of the program clear it, as a run does? XBIC read whole.
# Usage: pk5.sh DORY_NEW DORY_FAULT OUTDIR
N=$1
F=$2
O=$3
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
mkdir -p "$O"
pp() { "$N" e200 poke 0xC3FF00F0 0x$2 $P > "$O/b$b-$1.txt" 2>&1; echo "b$b $1 pit rc=$?" >> "$O/pk5.txt"; }
for b in 1 2 3; do
  "$N" e200 reset $P > "$O/b$b-reset.txt" 2>&1
  sleep 1
  "$N" e200 halt $P > /dev/null 2>> "$O/b$b.err"
  "$N" e200 nexus read 0xFFF08000 32 --json $P > "$O/b$b-xbic-clean.json" 2>&1
  "$F" e200 poke 0xC3FF0000 0x1 $P > "$O/b$b-fault.txt" 2>&1
  echo "b$b fault rc=$?" >> "$O/pk5.txt"
  "$N" e200 nexus read 0xFFF08000 32 --json $P > "$O/b$b-xbic-fault.json" 2>&1
  pp after 22222222
  "$N" e200 step $P > "$O/b$b-step1.txt" 2>&1
  pp step1 33333333
  "$N" e200 step 10 $P > "$O/b$b-step10.txt" 2>&1
  pp step11 44444444
  "$N" e200 nexus write 0xC3FF00F0 0x0 --no-readback $P >> "$O/b$b.err" 2>&1
done
"$N" e200 reset $P > "$O/end-reset.txt" 2>&1
sleep 2
"$N" e200 status $P > "$O/end-status.txt" 2>&1
cat "$O/pk5.txt" "$O/end-status.txt"
