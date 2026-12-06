#!/bin/bash
# read-audit.md CM1: what the stock image does when f_008141f4's CMU_5 ISR switch takes a flag case. Break after
# the ISR load (0x0081453A), then either go on (control) or set the pc to the case-1 arm (0x0081455E, as if
# ISR & 0xF == 1). Usage: cm1.sh DORY OUTDIR
D=$1
O=$2
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
mkdir -p "$O"
q() { "$D" "$@" $P; }
rg() { q e200 regs --json 2>> "$O/$t.err" | jq -c '.result.regs | {pc: .cpuscr.pc, msr: .cpuscr.msr, lr: .lr, srr0: .srr0, srr1: .srr1, esr: .esr, r3: .gpr[3]}'; }
for f in control case1; do
  for b in 1 2 3; do
    t=$f-b$b
    q e200 reset > "$O/$t-reset.txt" 2>&1
    sleep 5
    q e200 break 0x0081453A > /dev/null 2>> "$O/$t.err"
    q e200 wait --seconds 3 --json > "$O/$t-wait1.json" 2>> "$O/$t.err"
    echo "$t hit $(rg)" >> "$O/cm1.txt"
    q e200 clear > /dev/null 2>> "$O/$t.err"
    if [ $f = case1 ]; then q e200 set-pc 0x0081455E > /dev/null 2>> "$O/$t.err"; fi
    q e200 break 0x0081AA78 > /dev/null 2>> "$O/$t.err"
    q e200 go > /dev/null 2>> "$O/$t.err"
    q e200 wait --seconds 2 --json > "$O/$t-wait2.json" 2>> "$O/$t.err"
    echo "$t wait2 $(jq -c '{ok, running: .result.running, pc: .result.pc}' "$O/$t-wait2.json" 2>/dev/null)" >> "$O/cm1.txt"
    q e200 halt > /dev/null 2>> "$O/$t.err"
    echo "$t after $(rg)" >> "$O/cm1.txt"
    q e200 clear > /dev/null 2>> "$O/$t.err"
  done
done
q e200 reset > "$O/end-reset.txt" 2>&1
sleep 1
q e200 status | tee "$O/end-status.txt"
cat "$O/cm1.txt"
