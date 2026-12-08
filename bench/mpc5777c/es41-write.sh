#!/bin/bash
# ES41 write (N list 41 G9208, m77-etpu's word: SDM_C +0xF00, past P271's allocations at +0x4e8, zeroed by the loader,
# never reached by the microcode; pre-registered 2026-12-08, run only after m77-etpu has checked the dry run). P271's AN4907 cut image, 20 s, then on eTPU_C (CnCR read on ch2, INJ) the
# global SCRATCH (+0xF00, 32-bit word write) 0 -> 0xa5a5a5a5 and HALF (+0xF02, 16-bit sub-word write) 0 -> 0x1234,
# each its own command, named with --global (G9206). Predictions: the dry runs say a 32-bit write at 0xffe08f00,
# RWD 0xa5a5a5a5, bytes 0xffffffff, was 0x0, and a 16-bit Nexus write at 0xffe08f02, RWD 0x00003412 (SW37's layout),
# bytes 0x0000ffff, was 0x0; 0xffe08efc..0xffe08f07 read 0 0 0 and the INJ frame 0x020004c8 0x020004d0 0x010004e0 0
# and the writes: "reads 0xa5a5a5a5", "with every write in, 0xffe08f00 read 0xa5a5a5a5", "restored 0x0, reads 0x0";
# then "reads 0x1234", "0xffe08f00 read 0x00001234", restored 0x0; 0xffe08efc and 0xffe08f04 0 in every read, the
# INJ frame the same before and after; every command rc 0.
D=~/dory-5777w/host/target/release/dory
P="--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 6000"
O=~/es41-n41/write; mkdir -p $O
cd ~
n=0
ex() { n=$((n + 1)); local f=$(printf "%s/%02d.txt" "$O" $n); { echo "\$ dory $*"; timeout 180 $D "$@" $P 2>&1; echo "(rc $?)"; } > $f; }
ex e200 reset --halt --json
ex e200 run-ram etpu-probe/p271_an4907-cut.bin --at 0x40074000 --entry 0x4007e000 --swt-off --json
sleep 20
ex e200 nexus read 0xFFE08EFC 12
ex e200 nexus read 0xFFE084A0 16
ex e200 etpu set 2 scratch=0xa5a5a5a5 --engine c --global scratch@0xf00 --restore
ex e200 nexus read 0xFFE08EFC 12
ex e200 etpu set 2 half=0x1234 --engine c --global half@0xf02/16 --restore
ex e200 nexus read 0xFFE08EFC 12
ex e200 nexus read 0xFFE084A0 16
ex e200 reset
for f in $O/0[3-9].txt $O/1*.txt; do [ -f $f ] && grep -v '^\$' $f | grep -v "core running" | tr '\n' ' ' | cut -c1-320 && echo; done
grep -h "(rc" $O/*.txt | sort | uniq -c
# Run 2026-12-08 (nexus-runs/es41-n41/write, dory 332e284, after m77-etpu's OK): every prediction held, 10 commands rc 0.
# "with every write in, 0xffe08f00 read 0xa5a5a5a5", then "... read 0x00001234" for the 16-bit one (not 0x3412),
# both restored to 0; 0xffe08efc/f00/f04 read 0 between and after, the INJ frame the same before and after.
