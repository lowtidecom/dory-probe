#!/bin/bash
# errata-debug.md PK3 (G8061): MCSR and friends after a faulted debugger load, and whether clearing MCSR ends the
# ERR on later stores. Usage: pk3.sh DORY_NEW DORY_FAULT OUTDIR (DORY_FAULT: a build with the G8060 bug, dory-n35)
N=$1
F=$2
O=$3
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
mkdir -p "$O"
pk() { "$N" e200 nexus read $1 4 --json $P | jq -r '.result.words[0]'; }
sp() { for r in mcsr mcsrr0 mcsrr1 mcar esr srr0 srr1; do
         v=$("$N" e200 spr $r --json $P 2>> "$O/b$b.err" | jq -r '.result.value // "fail"'); printf '%s=%s ' $r $v; done; }
for b in 1 2 3; do
  "$N" e200 reset $P > "$O/b$b-reset.txt" 2>&1
  sleep 1
  "$N" e200 halt $P > /dev/null 2>> "$O/b$b.err"
  echo "b$b halted $(sp)" >> "$O/pk3.txt"
  "$N" e200 poke 0xC3FF00F0 0x11111111 $P > "$O/b$b-clean.txt" 2>&1
  echo "b$b clean poke LDVAL rc=$? nexus $(pk 0xC3FF00F0)" >> "$O/pk3.txt"
  "$F" e200 poke 0xC3FF0000 0x1 $P > "$O/b$b-fault.txt" 2>&1
  echo "b$b fault poke MCR rc=$? $(sp)" >> "$O/pk3.txt"
  "$N" e200 poke 0xC3FF00F0 0x22222222 $P > "$O/b$b-after.txt" 2>&1
  echo "b$b after poke LDVAL rc=$? nexus $(pk 0xC3FF00F0)" >> "$O/pk3.txt"
  m=$("$N" e200 spr mcsr --json $P 2>> "$O/b$b.err" | jq -r '.result.value')
  "$N" e200 set-spr mcsr $m $P > "$O/b$b-clear.txt" 2>&1
  echo "b$b set-spr mcsr $m rc=$? $(sp)" >> "$O/pk3.txt"
  "$N" e200 poke 0xC3FF00F0 0x33333333 $P > "$O/b$b-cleared.txt" 2>&1
  echo "b$b cleared poke LDVAL rc=$? nexus $(pk 0xC3FF00F0)" >> "$O/pk3.txt"
  "$N" e200 nexus write 0xC3FF00F0 0x0 --no-readback $P >> "$O/b$b.err" 2>&1
  "$N" e200 nexus write 0xC3FF0000 0x0 --no-readback $P >> "$O/b$b.err" 2>&1
done
"$N" e200 reset $P > "$O/end-reset.txt" 2>&1
sleep 1
"$N" e200 status $P > "$O/end-status.txt" 2>&1
cat "$O/pk3.txt" "$O/end-status.txt"
