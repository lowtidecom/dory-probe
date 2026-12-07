#!/bin/bash
# BM1 (DORY-NEXT item 7, coordinator 2026-12-07): the MPC5777C's boundary-scan cell map from the chain, SAMPLE only.
# No EXTEST, HIGHZ or CLAMP is loaded: only IDCODE, BYPASS and SAMPLE (the part file's SAMPLE, 0b00011; `bs measure
# --no-extest`). The pads are driven by the core through their SIU GPIO, one at a time, as `check --pins`' walk did
# on 2026-12-05 (203 pads); devb-pins.csv now also has every wire fitted since (P5C C5-C12, C9-GND, C10-C11, C22-C23,
# the four J69 DSPI_A-C links; EMIOS14's LED was already there) as pull only. Pad 440 (TCRCLKC) and 450 (ETPUC9) have
# no GPIO in the part file, so nothing here can drive them.
# Pre-registered: the boundary register is one length on every SAMPLE; each floating pad comes out as one
# bidirectional cell (input = output) and one control cell below it, as on the MPC5606BK (G6798's run); a few cells
# move with nothing driven (clock pads: PCSA4 is the PHY's RX_CLK); the run ends with the part reset to run (stock,
# OSR 0x201) and the FCCU Normal. Then `bs write-bsdl` makes a BSDL from the map (the measured pins only).
# Usage: bm1.sh DORY OUTDIR
D=$1
O=$2
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
mkdir -p "$O"
cd "$(dirname "$0")"
ex() { echo "\$ dory $*" | tee -a "$O/bm1.txt"; "$D" "$@" $P 2>&1 | tee -a "$O/bm1.txt"; echo "(rc ${PIPESTATUS[0]})" | tee -a "$O/bm1.txt"; }
ex e200 status
ex bs length
ex bs length
ex bs measure --board devb-pins.csv --no-extest --out "$O/devb-map.json"
"$D" bs write-bsdl --map "$O/devb-map.json" --entity MPC5777C_DEVB_MEASURED --out "$O/mpc5777c-devb-measured.bsd" 2>&1 | tee -a "$O/bm1.txt"
ex e200 status
ex e200 safety
