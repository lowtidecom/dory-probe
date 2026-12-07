#!/bin/bash
# CLK28 (N, list 28 item 3, for H's clock reruns, list 23 item 4): `e200 clocks` (the part file's [clocks] reader,
# mpc5777c-siu-plldig) at m77-etpu's three P260 images, against P260's measured clocks (G8701). Each: `reset --halt`,
# the clock image run to `done` as P260 did (copies of ~/etpu-probe/p260c, p236c, p254c .vle.bin, stop 0x4007e1dc,
# 0x4007e1cc, 0x4007e1cc), `e200 clocks` halted, `go`, `e200 clocks` running, `reset` (stock back).
# Pre-registered (the reader before this run: host with the eTPU line, unit test the_mpc5777cs_clocks_at_p260s_three_images):
#  - registers: SYSDIV 0x05002111 / 0x05002111 / 0x05002011, PLL0DV 0x60035048, PLL1DV 0x00030019 / 0x00020016 /
#    0x00020016, PCSIFR 0x5 (PCSI, PCSMS 2: PLL1);
#  - from the registers, system 200 / 264 / 264 MHz, eTPU 192 / 192 / 96 MHz (P260 measured 200.0/192.0,
#    264.0/191.9, 263.6/96.0);
#  - measured (STM x 2) within 1% of the registers' system clock, wherever the STM counts (halted under the debug
#    freeze it may not: then the running read is the one that counts); crystal agrees (40 MHz).
# If PCSIFR isn't 0x5, the core clock line follows whatever it says, and that's the finding.
# Usage: clk28.sh DORY OUTDIR BINDIR
D=$1; O=$2; B=$3
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
mkdir -p "$O"
ex() { local n=$1; shift; { echo "\$ dory $*"; "$D" "$@" $P 2>&1; echo "(rc $?)"; } | tee "$O/$n.txt"; }
ex 00-stock e200 clocks --seconds 2
for x in "clk200 p260c 0x4007e1dc" "clk264 p236c 0x4007e1cc" "clk264e0 p254c 0x4007e1cc"; do
  set -- $x
  ex $1-0rh e200 reset --halt
  ex $1-1run e200 run-ram "$B/$2.vle.bin" --at 0x4007e000 --entry 0x4007e000 --stop $3 --seconds 5 --swt-off
  ex $1-2clk-halted e200 clocks --seconds 2
  ex $1-3go e200 go
  ex $1-4clk-running e200 clocks --seconds 2
  "$D" e200 clocks --seconds 2 $P --json > "$O/$1-4clk-running.json" 2>&1
  ex $1-5reset e200 reset
  sleep 1
done
ex 90-status e200 status
ex 91-stock e200 clocks --seconds 2
