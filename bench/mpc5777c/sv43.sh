#!/bin/bash
# SV43 (N list 43, G9214): periph --survey on stock in chunks of 25 blocks, one lock each; read-only, the core running.
# With the coordinator's limits (H's P403, G8530): halted and MDIS=1 blocks skipped, a block stops at its first bus
# error, Core0's PC FIFO + OSR checked at the start, every 10 blocks and at the end; a stopped core ends it.
# Pre-registered 2026-12-08: every chunk rc 0 and every PC check without "stuck"/"isn't running"; STCU2 and every
# other block whose SIU_HLTn bit is 1 named halted; FCCU NCF_S and SIU_RSR the same in safety before and after each
# chunk (the survey's bus errors raise no fault). A stopped core (rc 1, kind stopped) ends SV43 there and is recorded
# with the last block read; then e200 reset puts stock back.
# usage: sv43.sh CHUNK-NUMBER [FROM]
D=~/dory-5777w/host/target/release/dory
HW=~/dulse-hw-n33b
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
O=~/sv43-n43/c$1; mkdir -p $O
F=${2:+--from $2}
cd ~
n=0
ex() { n=$((n + 1)); local f=$(printf "%s/%02d.txt" "$O" $n); { echo "\$ dory $*"; timeout 900 $D "$@" $P 2>&1; echo "(rc $?)"; } > $f; }
ex e200 status
ex e200 safety
ex e200 periph --survey --model $HW --max-blocks 25 $F
ex e200 safety
ex e200 status
for f in $O/*.txt; do echo "== $f"; cut -c1-220 $f | head -60; done
grep -h "(rc" $O/*.txt | sort | uniq -c
# Run 2026-12-08 (nexus-runs/sv43-n43/c1-c4, dory ed817fc, a lock each; local driver sv43-drive.sh): all 94 blocks in
# four chunks (25, 25, 25, 19), 20 commands rc 0. Every PC check showed the core running stock (1-3 targets, all in
# 0x00811ab0..0x0081ab2e, OSR 0x201), none stuck. safety before and after each chunk identical: RSR 0x40008080 ERS,
# FCCU NORMAL, NCF 42/43 only. 36 blocks halted by SIU_HLT1/2 (STCU2, CRC, DECFILTER_A-L, DSPI_A-E, EMIOS_0/1,
# ETPU_AB/C, FEC, FLEXCAN_A-D, LFAST + SIPI, M_CAN_0/1, PSI5_0/1, SRX_0/1). 10 blocks stopped at their first bus
# error: CSE.CR, EBI.MCR, EIM.EICHD2_WORD2, EQADC_A/B.TST, IGF_0/1.MCR0, PASS.CIN0, REACM2.MCR, XBAR.PRS5. No block
# had MDIS 1. 4827 registers read, 649 not at reset (SIU 291, INTC 107, EDMA_A 92, EDMA_B 63 the most).
