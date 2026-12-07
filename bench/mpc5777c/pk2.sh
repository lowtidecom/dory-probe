#!/bin/bash
# errata-debug.md PK2: z7 peripheral pokes with e_stmw r31 (DORY_NEW) against PK1's e_stw (DORY_OLD), the exception
# SPRs read after each. Usage: pk2.sh DORY_NEW DORY_OLD OUTDIR
N=$1
OLD=$2
O=$3
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
mkdir -p "$O"
pk() { "$N" e200 nexus read $1 4 --json $P | jq -r '.result.words[0]'; }
rg() { "$N" e200 regs --json $P 2>> "$O/b$b.err" | jq -c '.result.regs | {pc: .cpuscr.pc, msr: .cpuscr.msr, srr0: .srr0, srr1: .srr1, esr: .esr}'; }
for b in 1 2 3; do
  "$N" e200 reset $P > "$O/b$b-reset.txt" 2>&1
  sleep 1
  "$N" e200 halt $P > /dev/null 2>> "$O/b$b.err"
  echo "b$b halted $(rg)" >> "$O/pk2.txt"
  "$OLD" e200 poke 0xC3FF00F0 0x11111111 $P > "$O/b$b-old.txt" 2>&1
  echo "b$b old poke LDVAL rc=$? nexus $(pk 0xC3FF00F0) $(rg)" >> "$O/pk2.txt"
  for w in 0xC3FF00F0:0x22222222 0xC3FF0000:0x1 0xC3FF00F8:0x0; do
    a=${w%:*}; v=${w#*:}
    "$N" e200 poke $a $v $P > "$O/b$b-new-$a.txt" 2>&1
    echo "b$b new poke $a $v rc=$? nexus $(pk $a) $(rg)" >> "$O/pk2.txt"
  done
  "$N" e200 nexus write 0xC3FF00F0 0x0 --no-readback $P >> "$O/b$b.err" 2>&1
  "$N" e200 nexus write 0xC3FF0000 0x0 --no-readback $P >> "$O/b$b.err" 2>&1
done
"$N" e200 reset $P > "$O/end-reset.txt" 2>&1
sleep 1
"$N" e200 status $P > "$O/end-status.txt" 2>&1
cat "$O/pk2.txt" "$O/end-status.txt"
