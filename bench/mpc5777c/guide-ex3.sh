#!/bin/bash
# docs/mpc5777c.md: what guide-ex2 couldn't show. sample and nexus watch with Core0 running (guide-ex2 left it halted
# at the watchpoint), the eTPU breakpoint, step and regs inside a thread (P104's eTPU_A thread at 0x800, as
# etpu-nexus.md runs 3-4), and ecc-inject into blank Large 1 then the erase. Never halts Core1; ends on stock.
# Usage: guide-ex3.sh DORY OUTDIR STOCK.bin P104.bin
D=$1
O=$2
S=$3
P104=$4
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
H=$(dirname "$0")
mkdir -p "$O"
n=0
ex() {
  n=$((n + 1))
  local f=$(printf "%s/%03d.txt" "$O" $n)
  { echo "\$ dory $*"; timeout 180 "$D" "$@" $P 2>&1; echo "(rc $?)"; } > "$f"
  cat "$f"; echo
}
cd "$H"
ex e200 reset --halt
ex e200 run-ram devb_dual_long.bin --at 0x40000000 --swt-off
sleep 0.5
ex e200 sample 0x40040004 0x40040008 --count 4 --seconds 1
ex e200 nexus watch 0x40040004 --write --seconds 2
ex e200 status --both
ex e200 safety --clear-ncf 42
ex e200 reset --halt
ex e200 run-ram "$P104" --at 0x4007e000 --entry 0x4007e000 --stop 0x4007e472 --seconds 5.0 --swt-off
sleep 0.5
ex e200 etpu status
ex e200 etpu break 0x804 --wait 1
ex e200 etpu break --clear
ex e200 etpu break 0x800 --wait 1
ex e200 etpu step 3
ex e200 etpu regs --cpba 0x40
ex e200 etpu break --clear
ex e200 etpu go
ex e200 reset
sleep 1
ex flash verify "$S" 0x00800000
ex e200 reset --halt
ex e200 ecc-inject 0x00840100 --first 55555555_55555555 --second AAAAAAAA_AAAAAAAA
ex flash erase 0x00840000 --reset-after
ex flash verify "$S" 0x00800000
ex e200 status
ex e200 safety
grep -h "(rc" "$O"/*.txt | sort | uniq -c
