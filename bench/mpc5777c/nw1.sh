#!/bin/bash
# read-audit.md NW1 (twelfth list item 3): Nexus running reads while Core0 sits in `wait`, against the stock loop
# running (busy-polling). Usage: nw1.sh DORY OUTDIR [N]
D=$1
O=$2
N=${3:-20}
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
mkdir -p "$O"
q() { "$D" "$@" $P; }
reads() { # $1 tag: N reads of each target, each compared with the halted reference
  for i in $(seq 1 $N); do
    for t in flash:0x00810000:4096 siu:0xC3F90004:8 sram:0x4007F000:16; do
      IFS=: read n a l <<< "$t"
      q e200 read $a $l --out "$O/$1-$n.bin" > /dev/null 2>> "$O/$1.err"
      if cmp -s "$O/$1-$n.bin" "$O/ref-$b-$n.bin"; then echo "$1 $n ok"; else echo "$1 $n DIFF"; fi
    done
  done | sort | uniq -c | sed "s/^/b$b /" >> "$O/nw1.txt"
}
for b in 1 2 3; do
  q e200 reset > "$O/b$b-reset.txt" 2>&1
  sleep 5
  q e200 halt > /dev/null 2>> "$O/b$b.err"
  # wait; e_b back to it, in SRAM nothing else uses (one aligned doubleword)
  q e200 poke 0x4007F000 0x7C00007C 0x79FFFFFC > "$O/b$b-poke.txt" 2>&1
  for t in flash:0x00810000:4096 siu:0xC3F90004:8 sram:0x4007F000:16; do
    IFS=: read n a l <<< "$t"
    q e200 read $a $l --out "$O/ref-$b-$n.bin" > /dev/null 2>> "$O/b$b.err"
  done
  q e200 go > /dev/null 2>> "$O/b$b.err"
  sleep 1
  reads b$b-loop
  q e200 halt > /dev/null 2>> "$O/b$b.err"
  echo "b$b loop halted at $(q e200 regs --json 2>> "$O/b$b.err" | jq -r '.result.regs.cpuscr.pc')" >> "$O/nw1.txt"
  q e200 set-pc 0x4007F000 > /dev/null 2>> "$O/b$b.err"
  q e200 go > /dev/null 2>> "$O/b$b.err"
  sleep 1
  reads b$b-wait
  for k in 1 2 3; do
    q e200 halt > /dev/null 2>> "$O/b$b.err"
    echo "b$b wait halt $k at $(q e200 regs --json 2>> "$O/b$b.err" | jq -c '.result.regs | {pc: .cpuscr.pc, msr: .cpuscr.msr, srr0: .srr0}')" >> "$O/nw1.txt"
    q e200 go > /dev/null 2>> "$O/b$b.err"
    sleep 0.5
  done
done
q e200 reset > "$O/end-reset.txt" 2>&1
sleep 1
q e200 status | tee "$O/end-status.txt"
cat "$O/nw1.txt"
