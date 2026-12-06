#!/bin/bash
# sysdiv-truth.md SD3: IAC breakpoints on the idle-loop chain alone (f_0081aa2c, f_00819a38, f_00819958,
# f_0081a8c8), LR at each hit. Usage: sd3.sh DORY OUTDIR
D=$1
O=$2
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
mkdir -p "$O"
q() { "$D" "$@" $P; }
for b in 1 2 3; do
  q e200 reset --halt > "$O/b$b-rh.txt" 2>&1
  for g in "0x0081AA2C 0x00819A38 0x00819958 0x0081A8C8"; do
    tag=$(echo $g | cut -c1-10)
    q e200 reset --halt > "$O/b$b-sd3-$tag-rh.txt" 2>&1
    for a in $g; do q e200 break $a > /dev/null 2>> "$O/b$b-sd3-$tag.err"; done
    : > "$O/b$b-sd3-$tag.txt"
    for i in $(seq 1 16); do
      q e200 go > /dev/null 2>> "$O/b$b-sd3-$tag.err"
      q e200 wait --seconds 3 --json > "$O/w.json" 2>> "$O/b$b-sd3-$tag.err" || { echo "no hit in 3 s" >> "$O/b$b-sd3-$tag.txt"; break; }
      q e200 regs --json 2>> "$O/b$b-sd3-$tag.err" | jq -c '.result.regs | {pc: .cpuscr.pc, lr: .lr, r3: .gpr[3], r30: .gpr[30]}' >> "$O/b$b-sd3-$tag.txt"
    done
    q e200 clear > /dev/null 2>&1
    echo "b$b SD3 $tag: $(wc -l < "$O/b$b-sd3-$tag.txt") lines"
  done
done
q e200 reset > "$O/end-reset.txt" 2>&1
sleep 1
q e200 status | tee "$O/end-status.txt"
