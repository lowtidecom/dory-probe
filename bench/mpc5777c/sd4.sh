#!/bin/bash
# sysdiv-truth.md SD4: one IAC breakpoint at a time down the command-loop path (f_0081ad5c --> f_0081a87c -->
# f_00819a38 --> f_0081aa2c / f_00819958), up to 4 hits each, pc LR r1 r3 r4 r31 at each hit.
# Usage: sd4.sh DORY OUTDIR
D=$1
O=$2
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
mkdir -p "$O"
q() { "$D" "$@" $P; }
for b in 1 2 3; do
  for a in 0x0081AE48 0x0081AF10 0x0081AF60 0x0081AF64 0x00819AC6 0x0081AA2C 0x00819958 0x0081A8C8; do
    q e200 reset --halt > "$O/b$b-$a-rh.txt" 2>&1
    q e200 break $a > /dev/null 2>> "$O/b$b-$a.err"
    : > "$O/b$b-$a.txt"
    for i in 1 2 3 4; do
      q e200 go > /dev/null 2>> "$O/b$b-$a.err"
      q e200 wait --seconds 5 --json > "$O/w.json" 2>> "$O/b$b-$a.err" || { echo "no hit in 5 s" >> "$O/b$b-$a.txt"; break; }
      q e200 regs --json 2>> "$O/b$b-$a.err" | jq -c '.result.regs | {pc: .cpuscr.pc, lr: .lr, r1: .gpr[1], r3: .gpr[3], r4: .gpr[4], r31: .gpr[31]}' >> "$O/b$b-$a.txt"
    done
    q e200 clear > /dev/null 2>&1
    echo "b$b $a: $(grep -c pc "$O/b$b-$a.txt") hits"
  done
done
q e200 reset > "$O/end-reset.txt" 2>&1
sleep 1
q e200 status | tee "$O/end-status.txt"
