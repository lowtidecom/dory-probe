#!/bin/bash
# errata-debug.md ST1 (Q12): sd5.sh's step off 0x0081AE48 by plain `e200 step` (masked now) and with --ints (the
# control, SD5's step). Usage: st1.sh DORY OUTDIR
D=$1
O=$2
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
mkdir -p "$O"
q() { "$D" "$@" $P; }
for f in masked ints; do
  for b in 1 2 3; do
    t=$f-b$b
    q e200 reset --halt > "$O/$t-rh.txt" 2>&1
    q e200 break 0x0081AE48 > /dev/null 2>> "$O/$t.err"
    q e200 go > /dev/null 2>> "$O/$t.err"
    q e200 wait --seconds 5 --json > "$O/$t-wait.json" 2>> "$O/$t.err"
    q e200 regs --json 2>> "$O/$t.err" | jq -c '.result.regs | {pc: .cpuscr.pc, msr: .cpuscr.msr, srr0: .srr0}' > "$O/$t.txt"
    q e200 clear > /dev/null 2>> "$O/$t.err"
    if [ $f = ints ]; then fl=--ints; else fl=; fi
    q e200 step $fl --json 2>> "$O/$t.err" | jq -c '.result.steps[0]' >> "$O/$t.txt"
    q e200 regs --json 2>> "$O/$t.err" | jq -c '.result.regs | {pc: .cpuscr.pc, msr: .cpuscr.msr, srr0: .srr0, srr1: .srr1}' >> "$O/$t.txt"
    echo "$t:"; cat "$O/$t.txt"
  done
done
q e200 reset > "$O/end-reset.txt" 2>&1
sleep 1
q e200 status | tee "$O/end-status.txt"
