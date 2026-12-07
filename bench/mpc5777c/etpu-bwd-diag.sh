#!/bin/bash
# N, item 1 diagnosis after etpu-bwd.sh's first run (no --data halt, 5 of 5 timed out): does CRANK write 0x18c (three
# bus reads); does an instruction break halt this image (positive control); does a write break with BWAM 0 (every
# address) halt; then BWAM halves to find the address bits the engine compares.
D=$1
O=$2
P210=$3
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
mkdir -p "$O"
n=0
ex() {
  n=$((n + 1))
  local f=$(printf "%s/%03d.txt" "$O" $n)
  { echo "\$ dory $*"; timeout 180 "$D" "$@" $P 2>&1; echo "(rc $?)"; } > "$f"
  cat "$f"; echo
}
ex e200 reset --halt
ex e200 run-ram "$P210" --at 0x4007b000 --entry 0x4007e000 --stop 0x4007e6ee --seconds 30 --swt-off
ex e200 read 0xffe08180 32
sleep 0.3
ex e200 read 0xffe08180 32
sleep 0.3
ex e200 read 0xffe08180 32
ex e200 etpu go --data 0 --mask 0 --rw write --engine c --wait 2
ex e200 etpu regs --engine c
ex e200 etpu go --engine c
ex e200 etpu go --data 0 --mask 0 --rw any --engine c --wait 2
ex e200 etpu go --engine c
for m in 0x2000 0x1000 0x0800 0x0400 0x0200; do
  ex e200 etpu go --data 0x18c --mask $m --rw write --engine c --wait 2
  ex e200 etpu go --engine c
done
ex e200 etpu go --data 0x18c --mask 0x3f80 --rw write --engine c --wait 2
ex e200 etpu go --engine c
ex e200 etpu go --data 0x18c --mask 0x3ffc --rw any --engine c --wait 2
ex e200 etpu go --engine c
ex e200 etpu status --engine c
ex e200 reset
sleep 1
ex e200 status
ex e200 safety
grep -h "(rc" "$O"/*.txt | sort | uniq -c
