#!/bin/bash
# AU25 (twenty-fifth list, item 3): `e200 audit` on every DEVB example dulse dev has (374e914a: devb_blink,
# devb_dspi_loop, devb_lin_loop, devb_sent_rx, devb_dual, devb_crc), each built by dulsec from dev with the pinned SVD
# (f374af80) and run from SRAM, against dulse's own static result for the same ELF (`dulsec check ELF --project
# examples/NAME --json`, in nexus-runs/au25-static/). The model is dev's hw (~/dulse-hw-n25).
#
# The static side, before any run: the walk reports no field-rule diagnostic on any of the six (its only codes are
# E9300, E9302 and W3005, none about a peripheral field), and dulsec build says 0 errors on all six; devb_crc has
# W9341 (its MPU table gives the core no read of SIU_SYSDIV, SIU_PCSIFR and PLLDIG_PLL0CR, which Dory's clock check
# reads before every command).
#
# Pre-registered:
#  - every example: no `never`/`only`/`as_stored` violation in a block the walk lists as touched, apart from fields
#    still at their SVD reset value (listed apart, as AU3); a violation in a touched block is a disagreement, a G row
#    for M (the rule) or C (the walk);
#  - blocks the example doesn't touch are at reset after `reset --halt`, so their findings are the reset group only;
#  - the MPU: every example but devb_dual turns MPU_0/MPU_1 on in `__reset` (dev's VLE MPU table), and Nexus reads
#    with Core0's rights (G8082, P292/P294). So each audit has bus errors in every block outside the build's table
#    (blink: all but SIU, PLLDIG, STM and the MPUs; the build prints each table) and none inside it; devb_dual has none;
#  - devb_crc: its table leaves out SIU_SYSDIV, SIU_PCSIFR and PLLDIG (W9341), so every command after its run-ram
#    fails at Dory's clock check ('Nexus read at ...: bus error'), the audit included, until `e200 reset --halt
#    --khz 1000` stops the core at the vector before `__reset` (G8082's recovery). If the audit runs, W9341's
#    mechanism is wrong somewhere: a row for C;
#  - stock before and after: the same as AU3 (PLLDIG.PLL1DV.MFD 10, allowed since G8547).
# Runs: nexus-runs/au25-run1-void (every run-ram failed at 6000 kHz, G8760: the audits read a halted reset core, so
# void); nexus-runs/au25-run2 (host 1c5e97c, firmware 25c4318). Results: DORY-NEXT G8479, G8762-G8764.
# Usage: au25.sh DORY OUTDIR HW BINDIR
D=$1; O=$2; HW=$3; B=$4
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
mkdir -p "$O"
ex() { local n=$1; shift; { echo "\$ dory $*"; "$D" "$@" $P 2>&1; echo "(rc $?)"; } | tee "$O/$n.txt"; }
aud() { local n=$1; shift; ex $n-st0 e200 status; ex $n e200 audit --model "$HW" "$@"; "$D" e200 audit --model "$HW" "$@" $P --json > "$O/$n.json" 2>&1; ex $n-st1 e200 status; }
ex s0-reset e200 reset; sleep 1
aud s1-stock
for e in devb_blink devb_dspi_loop devb_lin_loop devb_sent_rx devb_dual devb_crc; do
  ex $e-0rh e200 reset --halt
  ex $e-1load e200 run-ram "$B/$e.bin" --at 0x40000000
  sleep 1
  aud $e-2
done
# devb_crc leaves Dory locked out (W9341): G8082's recovery, at 1000 kHz, without the fixed 6000
{ echo "\$ dory e200 reset --halt --khz 1000"; "$D" e200 reset --halt --probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 1000 2>&1; echo "(rc $?)"; } | tee "$O/r0-recover.txt"
ex z0-reset e200 reset; sleep 1
aud z1-stock
