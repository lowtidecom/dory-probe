#!/bin/bash
# sysdiv-truth.md SD5: does a step off an IAC take a pending interrupt instead? Break at 0x0081AE48 (runs once a
# boot), go, wait, regs (msr), one `e200 step`, regs again. Usage: sd5.sh DORY OUTDIR
D=$1
O=$2
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
mkdir -p "$O"
q() { "$D" "$@" $P; }
for b in 1 2 3; do
  q e200 reset --halt > "$O/b$b-rh.txt" 2>&1
  q e200 break 0x0081AE48 > /dev/null 2>> "$O/b$b.err"
  q e200 go > /dev/null 2>> "$O/b$b.err"
  q e200 wait --seconds 5 --json > "$O/b$b-wait.json" 2>> "$O/b$b.err"
  q e200 regs --json 2>> "$O/b$b.err" | jq -c '.result.regs | {pc: .cpuscr.pc, msr: .cpuscr.msr, lr: .lr, srr0: .srr0}' > "$O/b$b.txt"
  q e200 clear > /dev/null 2>> "$O/b$b.err"
  q e200 step --json 2>> "$O/b$b.err" | jq -c '.result.steps[0]' >> "$O/b$b.txt"
  q e200 regs --json 2>> "$O/b$b.err" | jq -c '.result.regs | {pc: .cpuscr.pc, msr: .cpuscr.msr, lr: .lr, srr0: .srr0, srr1: .srr1}' >> "$O/b$b.txt"
  echo "b$b:"; cat "$O/b$b.txt"
done
q e200 reset > "$O/end-reset.txt" 2>&1
sleep 1
q e200 status | tee "$O/end-status.txt"
