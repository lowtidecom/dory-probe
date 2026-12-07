#!/bin/bash
# guide.md: real DEVB output for the README's MPC5777C guide (a capture, not a probe). Usage: gd1.sh DORY OUTDIR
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
# the stock image
run rh e200 reset --halt
run status-halted e200 status
run regs e200 regs
run reset e200 reset
sleep 1
run status e200 status
run count-insns e200 count --insns --seconds 1
run count-irqs e200 count --irqs --seconds 1
run pcfifo e200 pcfifo
run profile e200 profile --samples 200
run top e200 top --samples 100
run pmc e200 pmc --events cycles,insns,loads,stores --seconds 1
run safety e200 safety
run edma e200 edma
run etpu-a e200 etpu status
run etpu-c e200 etpu status --engine c
run dis e200 dis --count 8
# both cores: dual-loop.bin (Core0 counts X0 at 0x4001_0200, Core1 X1 at 0x4001_0208)
run rh2 e200 reset --halt
run load e200 run-ram "$L" --at 0x40010000 --swt-off
sleep 0.5
run status-both e200 status --both
run watch e200 nexus watch 0x40010208 --write --seconds 2
run halt-both e200 halt --both
run status-both-halted e200 status --both
run go-both e200 go --both
run top-dual e200 top --samples 50
# back to the stock image
run end-reset e200 reset
sleep 1
run end-status e200 status
