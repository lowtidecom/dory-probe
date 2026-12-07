#!/bin/bash
# docs/mpc5777c.md: the examples guide-ex.sh didn't have (Core0 halting commands, the eTPU debug commands on P210,
# loads, trace, flash crc, bus-watch, capture), plus a re-check of pins (G8368 dedup) and of etpu profile's refusal
# on stock (G8369). One board run, output kept for pasting. Never halts Core1; ends on stock, running.
# Usage: guide-ex2.sh DORY OUTDIR STOCK.bin P210.bin NAMES.h
D=$1
O=$2
S=$3
P210=$4
NM=$5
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
ex e200 reset
sleep 1
# re-checks
ex e200 pins 193,445,EMIOS14
ex e200 etpu profile --engine c --samples 100
# Core0 on stock: halt, look, step, break, go
ex e200 halt
ex e200 regs
ex e200 spr srr1
ex e200 faults
ex e200 step 3
ex e200 once 0x02
ex e200 exec 0x1BFFD000
ex e200 break 0x0081ab2e
ex e200 breaks
ex e200 go
ex e200 wait --seconds 2
ex e200 clear
ex e200 go
ex e200 count --irqs --seconds 1
ex e200 nexus reg 9
ex e200 nexus bus-watch 0x400019b4 --write --seconds 2
ex e200 safety --watch --seconds 3
# SRAM work from a halt at the reset vector
ex e200 reset --halt
ex e200 load devb_dual_long.bin --at 0x40000000
ex e200 read 0x40000000 32
ex e200 nexus write 0x4007f000 0x01020304 0x05060708
ex e200 set-spr sprg0 0x12345678
ex e200 spr sprg0
ex e200 set-pc 0x40000000
ex e200 trace devb_dual_long.bin --at 0x40000000 --steps 8 --out "$O/trace.json"
ex e200 reset --halt
ex e200 run-ram devb_dual_long.bin --at 0x40000000 --swt-off
sleep 0.5
ex e200 watchpoint 0x40040000 --write
ex e200 wait --seconds 2
ex e200 clear
ex e200 sample 0x40040004 --count 4 --seconds 1
ex e200 capture 0x40040000 --count 4 --seconds 5
ex e200 nexus watch 0x40040004 --write --seconds 2
ex e200 safety --clear-ncf 42
# flash crc from stock: reset into debug, the routine, reset after
ex e200 reset
sleep 1
ex flash crc 4096 --at 0x00800000 --file "$S" --reset-after
# the eTPU debug commands on P210 (eTPU_C running its set, Core0 stopped after the set-up)
ex e200 reset --halt
ex e200 run-ram "$P210" --at 0x4007b000 --entry 0x4007e000 --stop 0x4007e6ee --seconds 30 --swt-off
sleep 1
ex e200 etpu id
ex e200 etpu status --engine c
ex e200 etpu profile --engine c --samples 5000 --names "$NM"
ex e200 etpu halt --engine c
mpc=$(grep -o "microPC 0x[0-9a-f]*" "$(printf "%s/%03d.txt" "$O" $n)" | head -1 | cut -d' ' -f2)
ex e200 etpu step 3 --engine c
ex e200 etpu regs --engine c
ex e200 etpu force 0xf7c0407f --engine c
ex e200 etpu go --engine c
[ -n "$mpc" ] && ex e200 etpu break "$mpc" --engine c --wait 2
ex e200 etpu go --engine c
ex e200 etpu break --clear --engine c
ex e200 etpu cbi on --engine c
ex e200 etpu cbi off --engine c
ex e200 top --samples 100
ex e200 reset
sleep 1
ex e200 status
ex e200 safety
grep -h "(rc" "$O"/*.txt | sort | uniq -c
