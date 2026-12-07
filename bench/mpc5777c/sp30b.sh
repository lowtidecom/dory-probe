#!/bin/bash
# SP30b (N, list 30 item 1): SP30 showed the RM map extraction one row off (its names sit on the next block's base),
# so STCU2 is the SVD's 0xC3FF4000, PCU 0xFFF50000 (M's ledger) and SSCM 0xFFFF8000. SP30 read STCU2 and PCU as
# 64-byte blocks: STCU2 bus-errored at word 0, PCU at +4. Here each register is read on its own, 4 bytes.
# Nexus reads only, stock running, nothing halted or written. FCCU before and after.
# Pre-registered: every STCU2 offset in the RM map (0-0x38, not SKC which is W) answers; LBS/LBE nonzero if the BAM
# ran off-line LBIST, else 0 (DCF unknown); PCU word 0 answers and some others bus-error (PCU has gaps);
# SSCM STATUS/MEMCONFIG answer with nonzero values (MEMCONFIG carries a part size).
# Usage: sp30b.sh DORY OUTDIR
D=$1; O=$2
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
mkdir -p "$O"
ex() { { echo "\$ dory $*"; "$D" "$@" $P 2>&1; echo "(rc $?)"; } | tee -a "$O/sp30b.txt"; }
ex e200 safety
for o in 0 4 C 10 14 18 1C 20 24 28 2C 30 34 38 3C 40 44 48 4C 50 54 58 5C 60 64; do ex e200 nexus read $(printf 0xC3FF40%02X 0x$o) 4; done
for o in 00 04 08 0C 10 14 18 1C 20 24 28 2C 30 34 38 3C; do ex e200 nexus read 0xFFF500$o 4; done
for o in 00 04 08 0C 10 14 18 1C; do ex e200 nexus read 0xFFFF80$o 4; done
ex e200 safety
ex e200 status
