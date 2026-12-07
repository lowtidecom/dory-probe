#!/bin/bash
# docs/mpc5777c.md: every example in the guide, run once on the DEVB as written, the output kept for pasting.
# Usage: guide-ex.sh DORY OUTDIR STOCK.bin [STUB.json]
D=$1
O=$2
S=$3
STUB=$4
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
ex e200 doctor
ex e200 status
ex e200 id
ex e200 safety
ex e200 safety --ncf-table fccu_ncf-64a9b99f.toml
ex e200 profile --samples 2000 --gap-ms 0
ex e200 top --samples 100
ex e200 pcfifo
ex e200 dis --count 8
ex e200 count --insns --seconds 1
ex e200 pmc --events cycles,insns,loads,stores --seconds 1
ex e200 clocks
ex e200 edma
ex e200 pins 193,445,EMIOS14
ex e200 peek 0x00800000 4
ex e200 nexus read 0x40000000 16
ex e200 etpu status
ex e200 etpu profile --engine c --samples 100
ex flash verify "$S" 0x00800000
ex flash plan devb_crc-c1.bin 0x00840000
ex flash devb_crc-c1.bin 0x00840000 --reset-after
ex flash verify devb_crc-c1.bin 0x00840000
ex flash erase 0x00840000 --reset-after
ex flash verify "$S" 0x00800000
ex e200 reset --halt
ex e200 poke 0x4007f000 0x11223344 0x55667788 0xcafef00d
ex e200 peek 0x4007f000 3
if [ -n "$STUB" ]; then
  ex e200 stub --image "$STUB" rsr sysdiv stm:1000
  ex e200 reset --halt
fi
ex e200 run-ram devb_dual_long.bin --at 0x40000000 --swt-off
sleep 0.5
ex e200 status --both
ex e200 safety --clear-ncf 42
ex e200 profile --cpu 1 --samples 500
ex e200 nexus read 0x40040000 16 --cpu 1
ex e200 top --samples 100
ex e200 safety
ex e200 reset
sleep 1
ex e200 status
grep -h "(rc" "$O"/*.txt | sort | uniq -c
