#!/bin/bash
# errata-debug.md RT1 (ERR002996): RTI_CVAL across debug halts with PIT_MCR FRZ 1, then FRZ 0 as the control.
# Usage: rt1.sh DORY OUTDIR [CYCLES]
D=$1
O=$2
N=${3:-150}
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
mkdir -p "$O"
q() { "$D" "$@" $P; }
pk() { q e200 peek $1 --json | jq -r '.result.words[0] // .result.value'; }
cyc() { # $1 tag, $2 count
  for i in $(seq 1 $2); do
    q e200 halt > /dev/null 2>> "$O/b$b.err"
    a=$(pk 0xC3FF00F4 2>> "$O/b$b.err"); c=$(pk 0xC3FF00F4 2>> "$O/b$b.err")
    q e200 go --tap-release > /dev/null 2>> "$O/b$b.err"
    echo "b$b $1 $i $a $c" >> "$O/rt1.txt"
  done
}
for b in 1 2 3; do
  q e200 reset > "$O/b$b-reset.txt" 2>&1
  sleep 1
  q e200 halt > /dev/null 2>> "$O/b$b.err"
  m=$(pk 0xC3FF0000 2>> "$O/b$b.err")
  echo "b$b stock MCR $m LDVAL $(pk 0xC3FF00F0) TCTRL $(pk 0xC3FF00F8)" >> "$O/rt1.txt"
  q e200 poke 0xC3FF0000 $(printf '0x%08X' $(( (m & ~0x4) | 0x1 ))) > /dev/null 2>> "$O/b$b.err"
  q e200 poke 0xC3FF00F0 0xFFFFFFFF > /dev/null 2>> "$O/b$b.err"
  q e200 poke 0xC3FF00F8 0x1 > /dev/null 2>> "$O/b$b.err"
  echo "b$b set MCR $(pk 0xC3FF0000) LDVAL $(pk 0xC3FF00F0) TCTRL $(pk 0xC3FF00F8)" >> "$O/rt1.txt"
  q e200 go --tap-release > /dev/null 2>> "$O/b$b.err"
  cyc frz1 $N
  q e200 halt > /dev/null 2>> "$O/b$b.err"
  q e200 poke 0xC3FF0000 $(printf '0x%08X' $(( m & ~0x5 ))) > /dev/null 2>> "$O/b$b.err"
  q e200 go --tap-release > /dev/null 2>> "$O/b$b.err"
  cyc frz0 20
  q e200 safety > "$O/b$b-safety.txt" 2>&1
  echo "b$b done: $(grep -c "b$b frz" "$O/rt1.txt") cycles"
done
q e200 reset > "$O/end-reset.txt" 2>&1
sleep 1
q e200 status | tee "$O/end-status.txt"
