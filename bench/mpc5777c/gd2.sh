#!/bin/bash
# guide.md, second capture: real DEVB output for the README's MPC5777C guide (a capture, not a probe). Usage: gd2.sh DORY OUTDIR
D=$1
O=$2
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
L=$(dirname "$0")/dual-loop.bin
mkdir -p "$O"
n=0
run() {
  local name=$1; shift
  n=$((n + 1))
  local f=$(printf "%s/%03d-%s" "$O" $n "$name")
  { echo "\$ dory $* $P"; timeout 120 "$D" "$@" $P; echo "(rc $?)"; } > "$f.txt" 2>&1
  echo "$n $name"
}
C=$(dirname "$0")/cov
# coverage on the stock image, against C's budget walk (coverage.md C1s)
run reset e200 reset
sleep 1
run coverage e200 coverage --elf "$C/devb-stock2.elf" --walk "$C/stock2-walk.json" --seconds 5
# both cores: dual-loop.bin (Core0 counts X0 at 0x4001_0200, Core1 X1 at 0x4001_0208)
run rh e200 reset --halt
run load e200 run-ram "$L" --at 0x40010000 --swt-off
sleep 0.5
run watch-x0 e200 nexus watch 0x40010200 --write --seconds 2
run halt-c1 e200 halt --cpu 1
run status-both e200 status --both
run go-c1 e200 go --cpu 1
# back to the stock image
run end-reset e200 reset
sleep 1
run end-status e200 status
