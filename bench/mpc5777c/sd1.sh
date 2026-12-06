#!/bin/bash
# sysdiv-truth.md SD1/SD2: the stock image's SIU_SYSDIV loads during boot (capture --read), then who calls the
# functions behind G7882 (IAC breakpoints, LR at each hit). Usage: sd1.sh DORY OUTDIR
D=$1
O=$2
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
mkdir -p "$O"
q() { "$D" "$@" $P; }
for b in 1 2 3; do
  q e200 reset --halt > "$O/b$b-rh.txt" 2>&1
  # SD1: every load from SYSDIV from the reset vector, 40 at most, 3 s quiet ends it
  q e200 capture 0xC3F909A0 --end 0xC3F909A4 --read --count 40 --seconds 3 --quiet --json > "$O/b$b-sd1.json" 2> "$O/b$b-sd1.err"
  echo "b$b SD1 rc=$? hits $(jq '.result.hits | length' "$O/b$b-sd1.json")"
  for g in "0x008132EC 0x00813574 0x0081A8C8 0x0081AA2C" "0x00819958 0x00819A38 0x008135B8 0x00813736"; do
    tag=$(echo $g | cut -c1-10)
    q e200 reset --halt > "$O/b$b-sd2-$tag-rh.txt" 2>&1
    for a in $g; do q e200 break $a > /dev/null 2>> "$O/b$b-sd2-$tag.err"; done
    : > "$O/b$b-sd2-$tag.txt"
    for i in $(seq 1 16); do
      q e200 go > /dev/null 2>> "$O/b$b-sd2-$tag.err"
      q e200 wait --seconds 3 --json > "$O/w.json" 2>> "$O/b$b-sd2-$tag.err" || { echo "no hit in 3 s" >> "$O/b$b-sd2-$tag.txt"; break; }
      q e200 regs --json 2>> "$O/b$b-sd2-$tag.err" | jq -c '.result.regs | {pc: .cpuscr.pc, lr: .lr, r3: .gpr[3], r30: .gpr[30]}' >> "$O/b$b-sd2-$tag.txt"
    done
    q e200 clear > /dev/null 2>&1
    echo "b$b SD2 $tag: $(wc -l < "$O/b$b-sd2-$tag.txt") lines"
  done
done
q e200 reset > "$O/end-reset.txt" 2>&1
sleep 1
q e200 status | tee "$O/end-status.txt"
