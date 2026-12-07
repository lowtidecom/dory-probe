#!/bin/bash
# AU27 (twenty-seventh list, item 2): AU25 again with C's G8783 (dulse dev 113057ff, m77-core 31455107):
# `[debug] mpu = "audit"` maps every peripheral the image stores to (`__reset`'s too, so SWT_A) read only for the
# debugger, on top of the part's [debugger] reads. It's opt-in (the default table is unchanged, C's Q1), so the six
# examples are built from a scratch copy of dev with `mpu = "audit"` in each dulse.toml (four had "read", devb_dual
# and devb_crc no [debug]); pinned SVD f374af80, as AU25. The model is AU25's (~/dulse-hw-n25), so only the MPU
# table changed. Static side: au27-static (build text with each table, `dulsec check --project`).
# Pre-registered:
#  - words read up from AU25 (blink 175, dspi_loop 195, lin_loop 176, sent_rx 189, crc 68 of 896) on the five with
#    a table, and no bus error in SWT_A or in any block the build's table lists; devb_dual 896, as AU25;
#  - still no `never`/`only`/`as_stored` violation in a block the walk lists as touched, bar fields at reset (the
#    reset group); now-readable blocks may add findings in blocks the image doesn't touch: listed, not disagreements
#    unless the walk claims the block;
#  - devb_crc: no W9341 under "audit" (C's test for blink), so no SIU/PLLDIG bus errors;
#  - stock before and after the same as AU25.
# Run 1 (host and firmware de25ab9), all 39 commands rc 0. Against AU25 run 2, which was on host 1c5e97c: 56455be
# (G8763) has since dropped 8 words from the audit's plan (SIU's input-only GPDO, all readable), so it reads 888, not
# 896, and the raw counts aren't like for like. Words read, AU25 on today's plan --> AU27: blink 167 --> 168,
# dspi_loop 187 --> 188, lin_loop 168 --> 169, sent_rx 181 --> 182 (SWT_A, 1 word, each), crc 60 --> 236 (SIU 171,
# PLLDIG 4, SWT_A 1), dual 888 both. So "words read up" held on the same plan and was wrong as written (I missed the
# plan change). No bus error in SWT_A or any block a table lists: held. Findings: only reset-value ones in the five
# (DSPI_A/C DSICR1.TSBCNT, SRX_1 PRSC, as AU25), none in SIU/PLLDIG/SWT_A on crc; devb_dual's five non-reset
# (FEC.MMFR OP/ST, CSE.CMD, FCCU CFG_TO/NCF_TO) are AU25's same five, blocks the walk doesn't claim. No disagreement:
# held. Stock: the same non-reset pair (FCCU) before and after; 35 --> 12 findings is G8763. The static side is
# clean now too (au27-static: `dulsec check` 0 errors 0 warnings on all six, where AU25's had E9300/E9302, G8761).
# Usage: au27.sh DORY OUTDIR HW BINDIR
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
# kept from AU25 so the runs line up: a reset --halt at 1000 kHz before stock
{ echo "\$ dory e200 reset --halt --khz 1000"; "$D" e200 reset --halt --probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 1000 2>&1; echo "(rc $?)"; } | tee "$O/r0-recover.txt"
ex z0-reset e200 reset; sleep 1
aud z1-stock
